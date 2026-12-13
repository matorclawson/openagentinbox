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
  assert.throws(() => validateQuery('loader?file='+root+'/module!', root), /Raw root/);
  assert.throws(() => validateQuery('loader?file=%252Fwork!', root), /Nested percent/);
});
