import { readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join } from "node:path";

const ROOTS = ["src", "src-tauri/src", "scripts"];
const EXTENSIONS = new Set([".ts", ".tsx", ".js", ".mjs", ".rs"]);
const NON_ENGLISH = /[Ѐ-ӿԀ-ԯꙀ-ꙟ]/;

function collectFiles(dir, out) {
  for (const entry of readdirSync(dir)) {
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) collectFiles(path, out);
    else if (EXTENSIONS.has(extname(path))) out.push(path);
  }
  return out;
}

// Extract comments outside string literals; returns positions with Cyrillic text.
function findNonEnglishComments(source) {
  const hits = [];
  let line = 1;
  let col = 1;
  let i = 0;
  const advance = (ch) => {
    if (ch === "\n") {
      line += 1;
      col = 1;
    } else {
      col += 1;
    }
    i += 1;
  };
  while (i < source.length) {
    const ch = source[i];
    const next = source[i + 1] ?? "";
    if (ch === "/" && next === "/") {
      const startLine = line;
      const startCol = col;
      let text = "";
      while (i < source.length && source[i] !== "\n") {
        text += source[i];
        advance(source[i]);
      }
      if (NON_ENGLISH.test(text)) hits.push({ line: startLine, col: startCol, text: text.trim() });
    } else if (ch === "/" && next === "*") {
      const startLine = line;
      const startCol = col;
      let text = "/*";
      advance(ch);
      advance(next);
      while (i < source.length && !(source[i] === "*" && source[i + 1] === "/")) {
        text += source[i];
        advance(source[i]);
      }
      if (i < source.length) {
        text += "*/";
        advance(source[i]);
        advance(source[i]);
      }
      if (NON_ENGLISH.test(text)) hits.push({ line: startLine, col: startCol, text: text.trim() });
    } else if (ch === '"' || ch === "`") {
      advance(ch);
      while (i < source.length && source[i] !== ch) {
        if (source[i] === "\\") advance(source[i]);
        if (i < source.length) advance(source[i]);
      }
      if (i < source.length) advance(source[i]);
    } else if (ch === "'") {
      // Skip char literals like '\'' or 'a'; ignore lifetimes in Rust ('a).
      const rest = source.slice(i, i + 4);
      const charLiteral = /^'(\\.|[^'\\\n])'/.exec(rest);
      if (charLiteral) {
        for (const c of charLiteral[0]) advance(c);
      } else {
        advance(ch);
      }
    } else {
      advance(ch);
    }
  }
  return hits;
}

let failures = 0;
for (const root of ROOTS) {
  for (const file of collectFiles(root, [])) {
    const hits = findNonEnglishComments(readFileSync(file, "utf8"));
    for (const hit of hits) {
      failures += 1;
      console.error(
        `${file}:${hit.line}:${hit.col} error English-only comments required, found non-English comment: ${hit.text}`
      );
    }
  }
}

if (failures > 0) {
  console.error(`check-english-comments: ${failures} non-English comment(s) found.`);
  process.exit(1);
}
console.log("check-english-comments: all comments are English-only.");
