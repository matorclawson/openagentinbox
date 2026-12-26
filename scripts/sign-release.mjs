// Sign a built release. Run by the holder of the release key, on their own computer:
//   node scripts/sign-release.mjs RELEASE-DIR PRIVATE-KEY.pem
// Writes MANIFEST.json.sig and the installer's .sig. The build itself stays unsigned and reproducible.
import { createHash, createPrivateKey, sign } from 'node:crypto'
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const [dir, keyPath] = process.argv.slice(2)
if (!dir || !keyPath) throw Error('Usage: sign-release.mjs RELEASE-DIR PRIVATE-KEY.pem')
const key = createPrivateKey(readFileSync(keyPath))
if (key.asymmetricKeyType !== 'ed25519') throw Error('The release key is not an Ed25519 key')

const bytes = readFileSync(join(dir, 'MANIFEST.json'))
const { version, commit, artifacts } = JSON.parse(bytes.toString())
const signature = (data) => sign(null, data, key).toString('base64') + '\n'

// Check every digest before writing any signature.
const files = new Map()
for (const { file, sha256 } of Object.values(artifacts)) {
  if (createHash('sha256').update(readFileSync(join(dir, file))).digest('hex') !== sha256)
    throw Error('The manifest digest is not that of ' + file)
  files.set(file, sha256)
}
for (const [file, sha256] of files)
  writeFileSync(join(dir, file + '.sig'), signature(Buffer.from(`openagentinbox.release.1\n${file}\n${version}\n${commit}\n${sha256}\n`)))
writeFileSync(join(dir, 'MANIFEST.json.sig'), signature(bytes))
console.log('signed ' + version + ' at ' + commit)
