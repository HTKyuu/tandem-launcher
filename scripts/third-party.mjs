// Writes THIRD-PARTY.md: whose code is inside the app and under which licenses.
// Run it with `node scripts/third-party.mjs` after the dependencies have changed.
import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const run = (program, ...args) =>
  execFileSync(program, args, { encoding: "utf8", maxBuffer: 1e9 });
const TARGETS = ["x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu"];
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
function missingTexts() {
  const own = (file) => readFileSync(`scripts/licenses/${file}`, "utf8").trim();
  return {
    ...Object.fromEntries(
      ["accesskit", "accesskit_atspi_common", "accesskit_consumer", "accesskit_macos", "accesskit_unix", "accesskit_windows"].map((name) => [
        name,
        [own("accesskit.txt"), own("accesskit-chromium.txt")],
      ]),
    ),
    harfrust: [own("harfrust.txt")],
    pathfinder_geometry: [own("pathfinder.txt")],
    pathfinder_simd: [own("pathfinder.txt")],
    lyon_geom: [own("lyon.txt")],
    lyon_path: [own("lyon.txt")],
    svg_fmt: [own("lyon.txt")],
    profiling: [own("profiling.txt")],
    "profiling-procmacros": [own("profiling.txt")],
    seahash: [own("seahash.txt")],
    spirv: [own("rspirv.txt")],
    taffy: [own("taffy.txt")],
    "zed-xim-ctext": [own("xim.txt")],
    "zed-xim-parser": [own("xim.txt")],
    "webview2-com": [own("webview2-rs.txt")],
    "webview2-com-macros": [own("webview2-rs.txt")],
    // Also has Microsoft's own code in it.
    "webview2-com-sys": [own("webview2-rs.txt"), own("webview2-sdk.txt")],
  };
}

function crates() {
  // Only what can end up in the app, so nothing for building or testing.
  const used = new Set();
  for (const target of TARGETS) {
    const tree = run("cargo", "tree", "--locked", "-e", "normal", "--target", target, "--prefix", "none", "-f", "{p}");
    for (const line of tree.split("\n")) used.add(line.split(" ").slice(0, 2).join(" "));
  }
  const all = JSON.parse(run("cargo", "metadata", "--locked", "--format-version", "1"));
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

const parts = crates();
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
  texts: texts("assets/fonts"),
});

// Only the AppImage has it, as its first part. See scripts/linux/package.sh.
parts.push({
  name: "AppImage runtime",
  version: "20251108",
  license: "MIT, with parts under others",
  url: "https://github.com/AppImage/type2-runtime/tree/20251108",
  texts: ["appimage-runtime.txt", "libfuse.txt"].map((file) => readFileSync(`scripts/licenses/${file}`, "utf8").replace(/\r\n/g, "\n").trim()),
});

const others = missingTexts();
// All of these are made in one place, https://github.com/madsmtm/objc2.
const isOfObjc2 = (name) => /^(objc2(-.+)?|objc-sys|block2|dispatch2)$/.test(name);
const objc2 = [readFileSync("scripts/licenses/objc2.txt", "utf8").trim()];
for (const part of parts) {
  if (part.texts.length === 0) part.texts = others[part.name] ?? (isOfObjc2(part.name) ? objc2 : []);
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

Tandem Launcher contains the parts below. They belong to their authors and stay under their own licenses, not under the one in \`LICENSE.md\`. They are used unchanged, except for GPUI: the app has a changed copy of it, which is in \`vendor/gpui\` of the app's source code, with a note at each change. Each link leads to the source code. This file is made by \`scripts/third-party.mjs\`.

${parts.map(row).join("\n")}

## License texts

${[...users.values()].map(({ text, names }) => `### ${[...names].join(", ")}\n\n~~~~text\n${text}\n~~~~`).join("\n\n")}
`,
);
console.log(`${parts.length} parts, ${users.size} texts`);
