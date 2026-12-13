import { test } from 'node:test';
import assert from 'node:assert/strict';
import { normalizeIdentity, rootPatterns, validateQuery } from '../stable-module-ids.mjs';

test('module identities normalize root without changing sibling or path case', () => {
  const root = '/work/Ab/web';
  assert.equal(normalizeIdentity('/work/Ab/web/app', root), '<ROOT>/app');
  assert.equal(normalizeIdentity('/work/Ab/web2/app', root), '/work/Ab/web2/app');
  assert.equal(normalizeIdentity('%2fwork%2F%41b%2fweb%2Fapp', root), '%ROOT%%2Fapp');
  assert.equal(normalizeIdentity('%2Fwork%2Fab%2Fweb%2Fapp', root), '%2Fwork%2Fab%2Fweb%2Fapp');
  assert.throws(() => normalizeIdentity('<ROOT>', root), /sentinel/);
  assert.throws(() => rootPatterns('/work/é'), /unsupported/);
});

test('loader queries reject raw roots and nested escapes without rejecting subsequent loader paths', () => {
  const root = '/work/Ab/web';
  assert.doesNotThrow(() => validateQuery('loader??rule!'+root+'/module', root));
  assert.doesNotThrow(() => validateQuery('loader?label=25%25!', root));
  assert.doesNotThrow(() => validateQuery('loader?file='+root+'2/module!', root));
  assert.throws(() => validateQuery('loader?file='+root+'/module!', root), /Raw root/);
  assert.throws(() => validateQuery('loader?file='+root+'&other=value!', root), /Raw root/);
  assert.throws(() => validateQuery('loader?file='+encodeURIComponent(encodeURIComponent(root))+'!', root), /Nested encoded root/);
  assert.throws(() => validateQuery('loader?file='+encodeURIComponent(encodeURIComponent(root))+'%22!', root), /Nested encoded root/);
  assert.throws(() => validateQuery('loader?file='+encodeURIComponent(encodeURIComponent(encodeURIComponent(root)))+'!', root), /Nested encoded root/);
  assert.doesNotThrow(() => validateQuery('loader?label=25%25&other=%25C3%25A9!', root));
  assert.doesNotThrow(() => validateQuery('loader?file='+encodeURIComponent(root+'/page')+'&label=25%2525!', root));
  assert.throws(() => validateQuery('loader?file='+encodeURIComponent('%25'.repeat(1))+'25'.repeat(18)+'!', root), /encoding exceeds limit/);
  assert.throws(() => validateQuery('loader?file=%zz!', root), /Malformed percent/);
});

test('webpack hook assigns path-independent IDs and rejects unknown and duplicate IDs', async () => {
  const { stableModuleIds } = await import('../stable-module-ids.mjs');
  const setup = (root: string) => {
    const hooks: Record<string, (...args: any[]) => void> = {};
    const ids = new Map<object, string | number>();
    const compilation = {
      hooks: {
        beforeModuleIds: { tap: (_name: string, fn: (...args: any[]) => void) => { hooks.before = fn; } },
        afterOptimizeModuleIds: { tap: (_name: string, fn: (...args: any[]) => void) => { hooks.after = fn; } },
      },
      chunkGraph: {
        setModuleId: (mod: object, id: string | number) => ids.set(mod, id),
        getModuleId: (mod: object) => ids.get(mod) ?? null,
      },
    };
    const compiler = {
      context: root,
      hooks: { compilation: { tap: (_name: string, fn: (c: typeof compilation) => void) => fn(compilation) } },
    };
    stableModuleIds().apply(compiler);
    return { hooks, ids };
  };
  const a = setup('/work/a');
  const b = setup('/work/b');
  const modA = { identifier: () => 'next-flight-client-entry-loader?file=%2Fwork%2Fa%2Fpage!' };
  const modB = { identifier: () => 'next-flight-client-entry-loader?file=%2Fwork%2Fb%2Fpage!' };
  a.hooks.before([modA]);
  b.hooks.before([modB]);
  assert.equal(a.ids.get(modA), b.ids.get(modB));
  assert.doesNotThrow(() => a.hooks.after([modA]));

  const unknown = { identifier: () => 'other-loader?file=%2fwork%2fa%2Fpage!' };
  a.ids.set(unknown, 123);
  assert.throws(() => a.hooks.after([modA, unknown]), /Uncovered encoded root/);
  const duplicate = { identifier: () => 'another-loader' };
  a.ids.set(duplicate, a.ids.get(modA)!);
  assert.throws(() => a.hooks.after([modA, duplicate]), /Duplicate assigned module id/);
});
