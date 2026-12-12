import { cp, readFile, writeFile } from "node:fs/promises";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const iconSource = fileURLToPath(new URL("../src-tauri/ios/AppIcon.icon/", import.meta.url));
const projectRoot = process.argv[2] ? resolve(process.argv[2])
  : fileURLToPath(new URL("../src-tauri/gen/apple/", import.meta.url));
const projectFile = resolve(projectRoot, "haven.xcodeproj/project.pbxproj");
const project = await readFile(projectFile, "utf8");

const fileId = "484156454E494F5349434F4E"; // HAVENIOSICON
const resourceId = "484156454E494F5341535345"; // HAVENIOSASSE
const iconEntry = "isa = PBXFileReference; lastKnownFileType = folder.iconcomposer.icon;";
let updated = project;

function insertAfter(regexp, newLine) {
  const matches = [...updated.matchAll(regexp)];
  if (matches.length !== 1) {
    throw new Error(`Expected one generated Xcode project entry matching ${regexp}`);
  }
  const [line, indent] = matches[0];
  updated = updated.replace(line, `${line}\n${indent}${newLine}`);
}

// Pair the icon with Haven's existing app asset catalog in the target's Resources
// phase. Keep the catalog for Xcode's fallback and preserve local signing settings.
const existingIcon = /^([\t ]*)[A-F0-9]{24} \/\* AppIcon\.icon \*\/ = \{isa = PBXFileReference; .*path = AppIcon\.icon;.*\};$/gm;
const existing = [...project.matchAll(existingIcon)];
if (existing.length === 1) {
  const [line] = existing[0];
  updated = updated.replace(line, line.replace(/isa = PBXFileReference;(?: (?:lastKnownFileType|explicitFileType) = [^;]+;)?/, iconEntry));
  if (!updated.includes("/* AppIcon.icon in Resources */")) {
    throw new Error("AppIcon.icon must belong to the iOS target's Resources phase");
  }
} else {
  if (project.includes("/* AppIcon.icon */") || project.includes(fileId) || project.includes(resourceId)) {
    throw new Error("Conflicting AppIcon.icon entries in the generated iOS project");
  }
  insertAfter(/^([\t ]*)[A-F0-9]{24} \/\* Assets\.xcassets \*\/ = \{isa = PBXFileReference;.*\};$/gm,
    `${fileId} /* AppIcon.icon */ = {${iconEntry} path = AppIcon.icon; sourceTree = SOURCE_ROOT; };`);
  insertAfter(/^([\t ]*)[A-F0-9]{24} \/\* Assets\.xcassets in Resources \*\/ = \{isa = PBXBuildFile;.*\};$/gm,
    `${resourceId} /* AppIcon.icon in Resources */ = {isa = PBXBuildFile; fileRef = ${fileId} /* AppIcon.icon */; };`);
  insertAfter(/^([\t ]*)[A-F0-9]{24} \/\* Assets\.xcassets \*\/,\s*$/gm, `${fileId} /* AppIcon.icon */,`);
  insertAfter(/^([\t ]*)[A-F0-9]{24} \/\* Assets\.xcassets in Resources \*\/,\s*$/gm,
    `${resourceId} /* AppIcon.icon in Resources */,`);
}

await cp(iconSource, resolve(projectRoot, "AppIcon.icon"), { recursive: true });
if (updated !== project) await writeFile(projectFile, updated);
