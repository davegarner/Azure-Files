// Writes latest.json, the file installed apps read to find a newer version.
//
//   node scripts/update-manifest.mjs <version> <notes.txt> <out dir> [--from latest.json] <package>...
//
// A package is an updater file with its .sig next to it: *.app.tar.gz (macOS),
// *-setup.exe or *.msi (Windows). They are copied to <out dir> under the names
// they get on the release. --from keeps the packages of an earlier latest.json
// of the same version, to add another system to a release later.
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";

const RELEASES = "https://github.com/davegarner/Azure-Files/releases/download";

function fail(message) {
  console.error(message);
  process.exit(1);
}

/** Which computers a package is for, and its name on the release. */
function describe(name, version) {
  if (name.endsWith(".app.tar.gz")) {
    return { keys: ["darwin-aarch64"], asset: `Azure.Blob.Client_${version}_aarch64.app.tar.gz` };
  }
  if (!name.includes(`_${version}_x64`)) fail(`${name} is not a ${version} x64 installer`);
  const asset = name.replaceAll(" ", ".");
  if (name.endsWith("-setup.exe")) return { keys: ["windows-x86_64-nsis", "windows-x86_64"], asset };
  if (name.endsWith(".msi")) return { keys: ["windows-x86_64-msi"], asset };
  return fail(`Don't know what ${name} is`);
}

const args = process.argv.slice(2);
const from = args.indexOf("--from");
const earlier = from >= 0 ? JSON.parse(readFileSync(args.splice(from, 2)[1], "utf8")) : null;
const [version, notesFile, out, ...packages] = args;
if (!packages.length) fail("usage: update-manifest.mjs <version> <notes.txt> <out dir> [--from latest.json] <package>...");
if (!/^\d+\.\d+\.\d+$/.test(version)) fail(`${version} is not a version`);
if (earlier && earlier.version !== version) fail(`--from is for ${earlier.version}, not ${version}`);

const platforms = { ...earlier?.platforms };
mkdirSync(out, { recursive: true });
for (const file of packages) {
  if (!existsSync(`${file}.sig`)) fail(`${file}.sig is missing: was the build given the private key?`);
  const signature = readFileSync(`${file}.sig`, "utf8").trim();
  // Installed apps refuse a package that is not signed for this very version.
  const signed = /\tversion:([^\t\n]+)/.exec(Buffer.from(signature, "base64").toString("utf8"))?.[1];
  if (signed !== version) fail(`${file} is signed for ${signed ?? "no version"}, not ${version}`);
  const { keys, asset } = describe(basename(file), version);
  copyFileSync(file, join(out, asset));
  for (const key of keys) platforms[key] = { signature, url: `${RELEASES}/v${version}/${asset}` };
}

const manifest = { version, notes: readFileSync(notesFile, "utf8").trim(), pub_date: new Date().toISOString(), platforms };
writeFileSync(join(out, "latest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
console.log(`latest.json for ${version}: ${Object.keys(platforms).join(", ")}`);
