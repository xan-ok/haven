export class DocumentFormatError extends Error {}

const documentTypes = new Set(["txt", "md", "markdown", "csv", "json", "xml", "rtf", "docx", "xlsx", "pptx"]);
const officeTypes = new Set(["docx", "xlsx", "pptx"]);

export function documentPreviewType(name) {
  const dot = name?.lastIndexOf(".") ?? -1;
  const type = dot >= 0 ? name.slice(dot + 1).toLowerCase() : "";
  return documentTypes.has(type) ? type : null;
}

export function isOfficeDocument(type) {
  return officeTypes.has(type);
}

export function decodeDocument(bytes) {
  let encoding = "utf-8";
  if (bytes[0] === 0xff && bytes[1] === 0xfe) encoding = "utf-16le";
  if (bytes[0] === 0xfe && bytes[1] === 0xff) encoding = "utf-16be";
  if (bytes[0] === 0xff && bytes[1] === 0xfe && bytes[2] === 0 && bytes[3] === 0) throw new DocumentFormatError("暂不支持 UTF-32 文档。");
  let text;
  try {
    text = new TextDecoder(encoding, { fatal: true }).decode(bytes);
  } catch {
    throw new DocumentFormatError("无法识别文档编码。请导出，或将原文件转换为 UTF-8 后重新导入。");
  }
  if (text.includes("\0")) throw new DocumentFormatError("文档包含无法读取的二进制内容。");
  return text;
}

export function readCsv(text, rowLimit = 500, columnLimit = 64) {
  const rows = [];
  let row = [];
  let fieldStart = 0;
  let quoted = false;
  let end = 0;
  let closedQuote = false;
  let truncated = false;

  function addField(index) {
    if (row.length >= columnLimit) {
      truncated = true;
      return;
    }
    const field = text.slice(fieldStart, index);
    row.push(closedQuote ? field.slice(1, -1).replaceAll('""', '"') : field);
  }

  for (; end < text.length; end += 1) {
    const char = text[end];
    if (quoted) {
      if (char === '"' && text[end + 1] === '"') end += 1;
      else if (char === '"') {
        quoted = false;
        closedQuote = true;
      }
      continue;
    }
    if (char === '"' && end === fieldStart) {
      quoted = true;
      continue;
    }
    if (char === "," || char === "\n" || char === "\r") {
      addField(end);
      if (char !== ",") {
        rows.push(row);
        if (char === "\r" && text[end + 1] === "\n") end += 1;
        if (rows.length === rowLimit) return { rows, truncated: truncated || end < text.length - 1 };
        row = [];
      }
      fieldStart = end + 1;
      closedQuote = false;
    } else if (closedQuote) {
      throw new DocumentFormatError("CSV 字段的引号格式有误。");
    }
  }
  if (quoted) throw new DocumentFormatError("CSV 字段缺少闭合引号。");
  if (fieldStart !== end || row.length) {
    addField(end);
    rows.push(row);
  }
  return { rows, truncated };
}

export function readMarkdown(text, limit = 500) {
  const blocks = [];
  let lines = [];
  let fence = null;
  function flush(kind) {
    if (lines.length) blocks.push({ kind, text: lines.join("\n") });
    lines = [];
  }
  for (const line of text.replaceAll("\r\n", "\n").split("\n")) {
    if (blocks.length >= limit) return { blocks, truncated: true };
    const boundary = line.match(/^\s*(`{3,}|~{3,})(.*)$/u);
    if (boundary && (!fence || (boundary[1][0] === fence[0] && boundary[1].length >= fence.length && !boundary[2].trim()))) {
      flush(fence ? "code" : "paragraph");
      fence = fence ? null : boundary[1];
    } else if (fence) {
      lines.push(line);
    } else {
      const heading = line.match(/^\s*(#{1,6})\s+(.+)$/u);
      const item = line.match(/^\s*(?:[-+*]|\d+[.)])\s+(.+)$/u);
      const quote = line.match(/^\s*>\s?(.*)$/u);
      if (heading || item || quote || !line.trim()) {
        flush("paragraph");
        if (heading) blocks.push({ kind: "heading", level: heading[1].length, text: heading[2] });
        if (item) blocks.push({ kind: "bullet", text: item[1] });
        if (quote) blocks.push({ kind: "quote", text: quote[1] });
      } else {
        lines.push(line);
      }
    }
  }
  flush(fence ? "code" : "paragraph");
  return { blocks, truncated: false };
}

export function prettyJson(text) {
  try {
    JSON.parse(text);
  } catch {
    throw new DocumentFormatError("JSON 格式有误，无法格式化预览。");
  }
  let indent = 0;
  let token = "";
  const output = [];
  const newline = () => "\n" + "  ".repeat(Math.min(indent, 24));
  // Preserve numeric lexemes and escape sequences exactly, including large integers.
  for (const part of text.matchAll(/"(?:[^"\\]|\\.)*"|[\[\]{},:]|[^\s\[\]{},:"]+/gsu)) {
    token = part[0];
    if (token === "{" || token === "[") {
      indent += 1;
      output.push(token, newline());
    } else if (token === "}" || token === "]") {
      indent -= 1;
      output.push(newline(), token);
    } else if (token === ",") {
      output.push(token, newline());
    } else {
      output.push(token === ":" ? ": " : token);
    }
    if (output.length > 100_000) return text;
  }
  return output.join("");
}

export function readRtf(text) {
  if (!/^\s*\{\\rtf\d/u.test(text))
    throw new DocumentFormatError("无法读取 RTF 文档。");
  const hidden = new Set(["fonttbl", "colortbl", "stylesheet", "info", "pict", "object", "header", "footer", "fldinst", "generator"]);
  const stack = [];
  let state = { hidden: false, skip: 1 };
  let skipNext = 0;
  const output = [];
  // Read display text and common control words. Skip destinations and embedded objects.
  for (const match of text.trim().matchAll(/\\([a-z]+)(-?\d+)? ?|\\'([0-9a-f]{2})|\\([^a-z])|([{}])|([^{}\\]+)/giu)) {
    const [, control, number, hex, escaped, brace, literal] = match;
    if (brace === "{") {
      if (stack.length >= 128) throw new DocumentFormatError("RTF 文档结构过于复杂。");
      stack.push(state);
      state = { ...state };
      continue;
    }
    if (brace === "}") {
      if (!stack.length) throw new DocumentFormatError("RTF 文档结构有误。");
      state = stack.pop();
      continue;
    }
    if (control === "bin") throw new DocumentFormatError("包含内嵌二进制内容的 RTF 暂不支持预览。");
    if (escaped === "*" || hidden.has(control)) state.hidden = true;
    if (state.hidden) continue;
    if (control === "uc") state.skip = Math.min(8, Math.max(0, Number(number)));
    if (control === "u") {
      output.push(String.fromCharCode(Number(number)));
      skipNext = state.skip;
    }
    if (control === "par" || control === "line") output.push("\n");
    if (control === "tab") output.push("\t");
    if (escapeText.has(escaped) || hex || literal) {
      const chunk = hex ? new TextDecoder("windows-1252").decode(Uint8Array.of(parseInt(hex, 16)))
        : (literal?.replace(/[\r\n]/gu, "") ?? escapeText.get(escaped));
      output.push(chunk.slice(skipNext));
      skipNext = Math.max(0, skipNext - chunk.length);
    }
    if (output.length > 150_000) throw new DocumentFormatError("RTF 文档结构过于复杂。");
  }
  if (stack.length) throw new DocumentFormatError("RTF 文档结构有误。");
  return output.join("");
}

const escapeText = new Map([["{", "{"], ["}", "}"], ["\\", "\\"], ["~", "\u00a0"], ["_", "\u2011"], ["-", "\u00ad"]]);

export function pageDocument(text, length = 20_000) {
  const pages = [];
  for (let start = 0; start < text.length;) {
    let end = Math.min(text.length, start + length);
    if (end < text.length) {
      const newline = text.lastIndexOf("\n", end - 1);
      if (newline > start + length / 2) end = newline + 1;
      else if (/[\uD800-\uDBFF]/u.test(text[end - 1])) end += 1;
    }
    pages.push(text.slice(start, end));
    start = end;
  }
  return pages;
}

export function prettyXml(text) {
  // Never resolve external entities. Mixed content and explicit space rules are preserved.
  if (/<!DOCTYPE\b/iu.test(text)) throw new DocumentFormatError("包含文档类型声明的 XML 暂不支持预览。");
  const xml = new DOMParser().parseFromString(text, "application/xml");
  if (xml.getElementsByTagName("parsererror").length) throw new DocumentFormatError("XML 格式有误，无法预览。");
  if (xml.getElementsByTagName("*").length > 8_000) return text;
  function indent(element, depth) {
    if (depth >= 24 || element.hasAttribute("xml:space") || !element.children.length) return;
    const children = Array.from(element.childNodes);
    if (children.some((child) => child.nodeType !== 1 && (child.nodeType !== 3 || child.data.trim()))) return;
    for (const child of children) {
      if (child.nodeType === 3) child.remove();
      else {
        indent(child, depth + 1);
        element.insertBefore(xml.createTextNode("\n" + "  ".repeat(depth + 1)), child);
      }
    }
    element.append(xml.createTextNode("\n" + "  ".repeat(depth)));
  }
  indent(xml.documentElement, 0);
  return new XMLSerializer().serializeToString(xml);
}
