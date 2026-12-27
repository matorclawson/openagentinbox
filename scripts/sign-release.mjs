// Sign a built release. Run by the holder of the release key, on their own computer:
//   node scripts/sign-release.mjs RELEASE-DIR PRIVATE-KEY.pem
// Writes MANIFEST.json.sig and the installer's .sig. The build itself stays unsigned and reproducible.
import { createHash, createPrivateKey, sign } from 'node:crypto'
import { closeSync, constants, fstatSync, openSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const [dir, keyPath] = process.argv.slice(2)
if (!dir || !keyPath) throw Error('Usage: sign-release.mjs RELEASE-DIR PRIVATE-KEY.pem')
const key = createPrivateKey(readFileSync(keyPath))
if (key.asymmetricKeyType !== 'ed25519') throw Error('The release key is not an Ed25519 key')

// Regular files in the release directory only, so no link leads a read or a signature elsewhere.
// The open follows no link and does not wait on a pipe; the type and the bytes are those of what was opened.
const input = (name) => {
  const irregular = () => Error('Not signing: ' + name + ' is not a regular file')
  let fd
  try {
    fd = openSync(join(dir, name), constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
  } catch (e) {
    throw e.code === 'ELOOP' ? irregular() : e
  }
  try {
    if (!fstatSync(fd).isFile()) throw irregular()
    return readFileSync(fd)
  } finally {
    closeSync(fd)
  }
}
const output = (name, text) => {
  rmSync(join(dir, name), { force: true })
  writeFileSync(join(dir, name), text, { flag: 'wx' })
}
const bytes = input('MANIFEST.json')
const manifest = JSON.parse(bytes.toString())
const signature = (data) => sign(null, data, key).toString('base64') + '\n'

// The same rules as updater/src/manifest.rs, all checked before anything is read by a name from the manifest
// or signed: the key holder signs only what the verifier would accept.
const exactly = (value, names) =>
  typeof value === 'object' && value !== null && !Array.isArray(value) &&
  Object.keys(value).sort().join() === [...names].sort().join()
const matches = (value, pattern) => typeof value === 'string' && pattern.test(value)
const refuse = (why) => { throw Error('Not signing: ' + why) }
// Exactly as the build writes it, which also rules out duplicate members.
if (bytes.toString() !== JSON.stringify(manifest, null, 2) + '\n') refuse('MANIFEST.json is not as the build writes it')
if (!exactly(manifest, ['schema', 'product', 'version', 'commit', 'released_at', 'artifacts'])) refuse('unexpected members')
const { schema, product, version, commit, released_at, artifacts } = manifest
if (schema !== 'zeo.release-manifest/v1' || product !== 'openagentinbox') refuse('not an OpenAgentInbox release manifest')
if (!matches(version, /^\d+\.\d+\.\d+$/) || !matches(commit, /^[0-9a-f]{40}$/) ||
    !matches(released_at, /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/)) refuse('version, commit or released_at is not valid')
if (typeof artifacts !== 'object' || artifacts === null || Array.isArray(artifacts) || !Object.keys(artifacts).length)
  refuse('no artifact')
const installer = `openagentinbox-install-${version}.sh`
for (const [platform, a] of Object.entries(artifacts)) {
  if (!['linux-amd64', 'linux-arm64'].includes(platform)) refuse('unknown platform')
  if (!exactly(a, ['file', 'sha256', 'sig_file']) || a.file !== installer || a.sig_file !== installer + '.sig')
    refuse(platform + ' does not name ' + installer + ' and its signature')
}

// Every digest before any signature.
const actual = createHash('sha256').update(input(installer)).digest('hex')
if (Object.values(artifacts).some((a) => a.sha256 !== actual)) refuse('the manifest digest is not that of ' + installer)
output(installer + '.sig', signature(Buffer.from(`openagentinbox.release.1\n${installer}\n${version}\n${commit}\n${actual}\n`)))
output('MANIFEST.json.sig', signature(bytes))
console.log('signed ' + version + ' at ' + commit)
