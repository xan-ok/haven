import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";

const cargo = ["--offline", "--locked", "--manifest-path", process.argv[2] ?? "src-tauri/Cargo.toml"];
const triple = "aarch64-apple-ios";
const tree = execFileSync(
  "cargo",
  ["tree", ...cargo, "--target", triple, "--features", "custom-protocol", "--edges", "normal",
    "--prefix", "none", "--no-dedupe", "--format", "{p}"],
  { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 },
);
const coordinates = new Set(tree.trim().split("\n"));
const metadata = JSON.parse(execFileSync(
  "cargo",
  ["metadata", ...cargo, "--filter-platform", triple, "--features", "custom-protocol", "--format-version", "1"],
  { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 },
));

const notices = new Map();
const missing = new Map();
const tracker = [];

function licenseText(value) {
  return value.replaceAll("\r\n", "\n").replace(/[ \t]+$/gm, "").trim();
}

function collect(directory, coordinates, license) {
  const header = license ? `${coordinates} [${license}]` : coordinates;
  const filenames = readdirSync(directory, { withFileTypes: true }).filter((file) =>
    file.isFile() && /^(?:licen[sc]e|copying|copyright|notice)(?:[_.-]|$)/i.test(file.name),
  );
  tracker.push(header);
  if (!filenames.length) missing.set(coordinates, header);
  for (const file of filenames.sort((left, right) => left.name.localeCompare(right.name))) {
    const text = licenseText(readFileSync(join(directory, file.name), "utf8"));
    const attribution = `${coordinates} · ${file.name}`;
    const owners = notices.get(text) ?? [];
    owners.push(attribution);
    notices.set(text, owners);
  }
}

for (const pkg of metadata.packages) {
  const coordinate = `${pkg.name} v${pkg.version}`;
  if (!pkg.source || !coordinates.has(coordinate)) continue;
  collect(dirname(pkg.manifest_path), coordinate, pkg.license);
}

const npm = JSON.parse(readFileSync("package-lock.json", "utf8"));
for (const [path, pkg] of Object.entries(npm.packages)) {
  // pdfjs-dist's optional Node canvas is not used inside the iOS WebView.
  if (!path || pkg.dev || pkg.optional) continue;
  const name = path.split("node_modules/").at(-1);
  collect(path, `${name} v${pkg.version}`, pkg.license);
}

const assets = ["public/pdfjs/cmaps/LICENSE", "public/pdfjs/standard_fonts/LICENSE_FOXIT",
  "public/pdfjs/standard_fonts/LICENSE_LIBERATION"];
for (const file of assets) {
  const text = licenseText(readFileSync(file, "utf8"));
  const owners = notices.get(text) ?? [];
  owners.push(`PDF.js · ${basename(file)}`);
  notices.set(text, owners);
}

const upstream = JSON.parse(readFileSync("docs/ios/UPSTREAM-NOTICES.json", "utf8"));
for (const { components, source, notice } of upstream) {
  const matching = components.filter((component) => missing.delete(component));
  if (!matching.length) continue;
  const normalized = licenseText(notice);
  const owners = notices.get(normalized) ?? [];
  owners.push(`${matching.join(", ")} · ${source}`);
  notices.set(normalized, owners);
}

const header = [
  "Haven iOS — Third-party notices",
  "This inventory is generated from the locked iOS Cargo normal dependency graph,",
  "runtime npm lockfile entries and bundled PDF.js resources. The list includes",
  "dependencies that build tooling can remove from the final compiled product.",
  "",
  "Locked component inventory",
  ...tracker.sort(),
  "",
  "Declared licenses without separate upstream notice text",
  ...[...missing.values()].sort(),
].join("\n");
const sections = [...notices].map(([notice, owners]) => `${owners.sort().join("\n")}\n\n${notice}`);
writeFileSync("docs/ios/THIRD-PARTY-NOTICES.txt", `${[header, ...sections].join("\n\n-----\n\n")}\n`);
console.log(`${tracker.length} components, ${sections.length} distinct notices, ${missing.size} without top-level notices`);
