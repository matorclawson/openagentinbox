import { createHash } from 'node:crypto';

const selectedLoaders = ['next-flight-client-entry-loader', 'next-client-pages-loader', 'next-app-loader/'];
const escape = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
const hex = (c) => /[A-F]/.test(c) ? `[${c}${c.toLowerCase()}]` : c;
const byte = (n) => [...n.toString(16).toUpperCase().padStart(2, '0')].map(hex).join('');

export function rootPatterns(root) {
  if (!root || !/^[\x20-\x7e]+$/.test(root)) throw new Error('Non-ASCII or empty webpack root unsupported');
  const pattern = [...root].map((c) => /[A-Za-z0-9_.~-]/.test(c)
    ? `(?:${escape(c)}|%${byte(c.charCodeAt(0))})` : `%${byte(c.charCodeAt(0))}`).join('');
  return {
    encoded: new RegExp(pattern + '(?=%2[fF]|%22|["&]|$)', 'g'),
    literal: new RegExp(escape(root) + '(?=/|["!|?]|$)', 'g'),
  };
}

export function normalizeIdentity(identity, root) {
  if (identity.includes('%ROOT%') || identity.includes('<ROOT>')) throw new Error('Reserved module identity sentinel');
  const { encoded, literal } = rootPatterns(root);
  return identity.replace(encoded, '%ROOT%').replace(literal, '<ROOT>');
}

export function validateQuery(identity, root) {
  const query = identity.split('!').map((part) => part.includes('?') ? part.slice(part.indexOf('?')) : '').join('&');
  if (new RegExp(escape(root) + '(?=/|["&!|?]|$)').test(query)) throw new Error('Raw root in module query');
  let decoded;
  try { decoded = decodeURIComponent(query); }
  catch { throw new Error('Malformed percent encoding in module query'); }
  const { encoded } = rootPatterns(root);
  if (encoded.test(decoded)) throw new Error('Nested encoded root in module query');
  // Inspect deeper escapes as bytes: a literal percent produced by the first
  // decode is valid, and unrelated UTF-8 escapes need not decode as text.
  // A root decoded by the first pass is expected. Hide those occurrences so
  // subsequent unrelated escapes cannot make them look deeply encoded.
  const literal = new RegExp(escape(root) + '(?=/|["&!|?]|$)', 'g');
  let marker = '__OAI_DECODED_ROOT__';
  while (decoded.includes(marker)) marker += '_';
  decoded = decoded.replace(literal, () => marker);
  for (let depth = 0; depth < 16; depth++) {
    const next = decoded.replace(/%[0-9a-fA-F]{2}/g, (escape) =>
      String.fromCharCode(parseInt(escape.slice(1), 16)));
    if (next === decoded) return;
    decoded = next;
    encoded.lastIndex = 0;
    literal.lastIndex = 0;
    if (encoded.test(decoded) || literal.test(decoded)) throw new Error('Nested encoded root in module query');
  }
  if (/%[0-9a-fA-F]{2}/.test(decoded)) throw new Error('Module query encoding exceeds limit');
}

export function stableModuleIds() {
  return { apply(compiler) {
    compiler.hooks.compilation.tap('StableModuleIds', (compilation) => {
      const normalizedIds = new Map();
      compilation.hooks.beforeModuleIds.tap('StableModuleIds', (modules) => {
        const used = new Map();
        for (const mod of modules) {
          const original = mod.identifier();
          if (!selectedLoaders.some((loader) => original.includes(loader))) continue;
          const normalized = normalizeIdentity(original, compiler.context);
          if (used.has(normalized) && used.get(normalized) !== original) throw new Error('Module identity collision');
          used.set(normalized, original);
          normalizedIds.set(mod, normalized);
          compilation.chunkGraph.setModuleId(mod, 'flight-' + createHash('sha256').update(normalized).digest('hex'));
        }
      });
      compilation.hooks.afterOptimizeModuleIds.tap('StableModuleIds', (modules) => {
        const seen = new Set();
        const { encoded } = rootPatterns(compiler.context);
        for (const mod of modules) {
          const identity = mod.identifier();
          const id = compilation.chunkGraph.getModuleId(mod);
          if (id === null) continue;
          const key = String(id);
          validateQuery(identity, compiler.context);
          if (seen.has(key)) throw new Error('Duplicate assigned module id ' + key);
          seen.add(key);
          const checked = key.startsWith('flight-') ? normalizedIds.get(mod) : identity;
          encoded.lastIndex = 0;
          if (!checked || encoded.test(checked)) throw new Error('Uncovered encoded root in module identity');
        }
      });
    });
  }};
}
