import test from "node:test";
import assert from "node:assert/strict";
import {
  decodeDocument, documentPreviewType, isOfficeDocument, pageDocument, prettyJson,
  readCsv, readMarkdown, readRtf,
} from "../src/ios/documentPreview.js";

test("only supported document suffixes opt into iOS document preview", () => {
  assert.equal(documentPreviewType("guide.MARKDOWN"), "markdown");
  assert.equal(documentPreviewType("archive.zip"), null);
  for (const suffix of ["docx", "xlsx", "pptx"]) assert.ok(isOfficeDocument(documentPreviewType("file." + suffix)));
  assert.equal(isOfficeDocument("docm"), false);
});

test("decode UTF-8 and BOM-marked UTF-16, reject malformed and binary text", () => {
  assert.equal(decodeDocument(new TextEncoder().encode("保险库")), "保险库");
  assert.equal(decodeDocument(Uint8Array.of(0xfe, 0xff, 0x4f, 0x60)), "你");
  assert.throws(() => decodeDocument(Uint8Array.of(0xc0, 0xaf)), /编码/);
  assert.throws(() => decodeDocument(Uint8Array.of(65, 0, 66)), /二进制/);
});

test("CSV parses commas, escaped quotes and multiline cells within limits", () => {
  assert.deepEqual(readCsv('a,b\r\n"line 1\nline 2","a,""b"""\r\nc,d\r\n'), {
    rows: [["a", "b"], ["line 1\nline 2", 'a,"b"'], ["c", "d"]],
    truncated: false,
  });
  assert.deepEqual(readCsv("a,b,c\nx,y,z", 1, 2), { rows: [["a", "b"]], truncated: true });
  assert.throws(() => readCsv('one,"two'), /闭合/);
});

test("Markdown classifies readable blocks while retaining raw markup as text", () => {
  assert.deepEqual(readMarkdown("# Notes\n\n<script>no()</script>\n\n~~~\n## no heading\n~~~\n> Quote").blocks, [
    { kind: "heading", level: 1, text: "Notes" },
    { kind: "paragraph", text: "<script>no()</script>" },
    { kind: "code", text: "## no heading" },
    { kind: "quote", text: "Quote" },
  ]);
});

test("JSON formatting preserves exact number, escape and whitespace lexemes inside strings", () => {
  const input = '{"big":123456789012345678901234,"string":"  \\n  ","array":[false,0]}';
  const formatted = prettyJson(input);
  assert.match(formatted, /123456789012345678901234/u);
  assert.match(formatted, /\n  "string":/u);
  assert.deepEqual(JSON.parse(formatted), JSON.parse(input));
  assert.throws(() => prettyJson('{"bad": }'), /格式/);
});

test("RTF reads Unicode and drops metadata and binary destinations", () => {
  assert.equal(readRtf(String.raw`{\rtf1\ansi{\fonttbl ignored}\uc1 Hello \u20320?\par next}`), "Hello 你\nnext");
  assert.throws(() => readRtf(String.raw`{\rtf1\ansi \bin2 AB}`), /内嵌/);
});

test("text pagination retains every character and does not split emoji surrogates", () => {
  const input = "1234🙂\n後";
  const pages = pageDocument(input, 5);
  assert.equal(pages[0], "1234🙂");
  assert.equal(pages.join(""), input);
});
