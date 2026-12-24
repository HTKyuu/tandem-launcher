// Writes THIRD-PARTY.md: whose code is inside the app and under which licenses.
// Run it with `npm run licenses` after the dependencies have changed.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const run = (program, ...args) =>
  execFileSync(program, args, { cwd: "src-tauri", encoding: "utf8", maxBuffer: 1e9 });
const TARGET = "x86_64-pc-windows-msvc";
const OWN = "tandem-launcher";

/** The license texts in a folder, each trimmed so that equal ones can be found. */
function texts(folder) {
  const isLicense = (name) =>
    /^(licen[cs]e|copying|copyright|notice|unlicense)/i.test(name) && !/\.(rs|js|html)$/i.test(name);
  return readdirSync(folder, { withFileTypes: true })
    .filter((entry) => entry.isFile() && isLicense(entry.name))
    .map((entry) => readFileSync(join(folder, entry.name), "utf8").replace(/\r\n/g, "\n").trim());
}

/** The texts of parts that come without one. */
function missingTexts(all) {
  const own = (file) => readFileSync(`scripts/licenses/${file}`, "utf8").trim();
  const from = (name) => all.find((part) => part.name === name)?.texts ?? [];
  return {
    // From the same repository.
    "alloc-stdlib": from("alloc-no-stdlib"),
    // The MPL-2.0 is the same for everyone.
    selectors: from("cssparser"),
    "webview2-com": [own("webview2-rs.txt")],
    "webview2-com-macros": [own("webview2-rs.txt")],
    // Also has Microsoft's own code in it.
    "webview2-com-sys": [own("webview2-rs.txt"), own("webview2-sdk.txt")],
  };
}

function crates() {
  // Only what can end up in the app, so nothing for building or testing.
  const tree = run("cargo", "tree", "--locked", "-e", "normal", "--target", TARGET, "--prefix", "none", "-f", "{p}");
  const used = new Set(tree.split("\n").map((line) => line.split(" ").slice(0, 2).join(" ")));
  const all = JSON.parse(run("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET));
  return all.packages
    .filter((p) => p.name !== OWN && used.has(`${p.name} v${p.version}`))
    .map((p) => ({
      name: p.name,
      version: p.version,
      license: p.license,
      url: `https://crates.io/crates/${p.name}/${p.version}`,
      texts: texts(dirname(p.manifest_path)),
    }));
}

function packages() {
  const lock = JSON.parse(readFileSync("package-lock.json", "utf8"));
  return Object.entries(lock.packages)
    .filter(([path, p]) => path && !p.dev && existsSync(path))
    .map(([path, p]) => {
      const name = path.slice(path.lastIndexOf("node_modules/") + "node_modules/".length);
      const url = `https://www.npmjs.com/package/${name}/v/${p.version}`;
      return { name, version: p.version, license: p.license, url, texts: texts(path) };
    });
}

const parts = [...crates(), ...packages()];
const rust = join(run("rustc", "--print", "sysroot").trim(), "share/doc/rust/licenses/Apache-2.0.txt");
parts.push({
  name: "Rust standard library",
  version: run("rustc", "--version").split(" ")[1],
  license: "MIT OR Apache-2.0",
  url: "https://github.com/rust-lang/rust",
  texts: [readFileSync(rust, "utf8").replace(/\r\n/g, "\n").trim()],
});
parts.push({
  name: "Onest",
  version: "font",
  license: "OFL-1.1",
  url: "https://github.com/simpals/onest",
  texts: texts("src/fonts"),
});

const others = missingTexts(parts);
for (const part of parts) {
  if (part.texts.length === 0) part.texts = others[part.name] ?? [];
}
const missing = parts.filter((part) => part.texts.length === 0);
if (missing.length > 0) {
  throw new Error(`no license text for ${missing.map((part) => part.name).join(", ")}`);
}

/** Which parts each text is for. Many differ only in where the lines break. */
const users = new Map();
for (const part of parts) {
  for (const text of part.texts) {
    const key = text.replace(/\s+/g, " ");
    const same = users.get(key) ?? { text, names: new Set() };
    same.names.add(part.name);
    users.set(key, same);
  }
}
const row = (p) => `- [${p.name} ${p.version}](${p.url}): ${p.license}`;

writeFileSync(
  "THIRD-PARTY.md",
  `# Parts by others

Tandem Launcher contains the parts below. They belong to their authors and stay under their own licenses, not under the one in \`LICENSE.md\`. They are used unchanged, and each link leads to the source code, also for those under the MPL-2.0. This file is made by \`npm run licenses\`.

${parts.map(row).join("\n")}

## License texts

${[...users.values()].map(({ text, names }) => `### ${[...names].join(", ")}\n\n~~~~text\n${text}\n~~~~`).join("\n\n")}
`,
);
console.log(`${parts.length} parts, ${users.size} texts`);
