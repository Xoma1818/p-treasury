// Запуск из корня проекта после npm ci. Анализ исходников без БД, сети и сборки.
import { readFileSync, readdirSync } from "node:fs";
import { posix as path } from "node:path";
import ts from "typescript";

const read = file => readFileSync(file, "utf8");
function walk(root) {
  return readdirSync(root, { withFileTypes: true }).flatMap(entry => {
    const file = path.join(root, entry.name);
    return entry.isDirectory() ? walk(file) : entry.isFile() ? [file] : [];
  });
}
const ui = walk("src").filter(file => /\.tsx?$/.test(file) && !/\.test\./.test(file));
const parts = {
  ui, css: walk("src").filter(f => f.endsWith(".css")),
  rustCore: walk("crates/core/src").filter(f => f.endsWith(".rs")),
  rustApp: walk("src-tauri/src").filter(f => f.endsWith(".rs")),
  sql: walk("crates/core/migrations").filter(f => f.endsWith(".sql")).sort(),
  rustIntegration: walk("crates/core/tests").filter(f => f.endsWith(".rs")),
  uiTests: walk("src").filter(f => /\.test\.tsx?$/.test(f)),
  windowTests: walk("e2e").filter(f => f.endsWith(".test.mjs")),
  workflows: walk(".github/workflows").filter(f => /\.ya?ml$/.test(f)),
};
const inventory = {};
for (const [part, files] of Object.entries(parts)) {
  const rows = files.map(file => {
    const text = read(file);
    return { file, lines: text.split("\n").length - Number(text.endsWith("\n")) };
  }).sort((a, b) => b.lines - a.lines);
  inventory[part] = {
    files: rows.length, lines: rows.reduce((total, row) => total + row.lines, 0),
    largest: rows.slice(0, 3),
  };
}
const imports = new Map(), calls = new Map(), dynamic = [];
for (const file of ui) {
  const unit = ts.createSourceFile(file, read(file), ts.ScriptTarget.Latest, true);
  const edges = [];
  function visit(node) {
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && node.expression.text === "invoke") {
      const name = node.arguments[0];
      if (name && ts.isStringLiteralLike(name)) {
        calls.set(name.text, [...(calls.get(name.text) ?? []), file]);
      } else dynamic.push(file);
    }
    if (ts.isImportDeclaration(node) && !node.importClause?.isTypeOnly) {
      const clause = node.importClause, bindings = clause?.namedBindings;
      if (!clause?.name && bindings && ts.isNamedImports(bindings)
          && bindings.elements.length && bindings.elements.every(item => item.isTypeOnly)) return;
      const spec = node.moduleSpecifier.text;
      if (spec.startsWith(".")) {
        const base = path.join(path.dirname(file), spec);
        const resolved = ["", ".tsx", ".ts", "/index.tsx", "/index.ts"].map(ext => base + ext).find(f => ui.includes(f));
        if (resolved) edges.push(resolved);
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(unit);
  imports.set(file, edges);
}
// Группы взаимно достижимых модулей по статическим относительным импортам.
const reachable = new Map();
for (const file of ui) {
  const seen = new Set(), todo = [file];
  while (todo.length) {
    const dep = todo.pop();
    if (!seen.has(dep)) {
      seen.add(dep);
      todo.push(...imports.get(dep));
    }
  }
  reachable.set(file, seen);
}
const cycles = [];
for (const file of ui) {
  const group = [...reachable.get(file)].filter(other => reachable.get(other).has(file)).sort();
  if (group.length > 1 && file === group[0]) cycles.push(group);
}
const block = read("src-tauri/src/lib.rs").split("tauri::generate_handler![")[1].split("]")[0];
const handlers = [...block.matchAll(/\b\w+::(\w+)/g)].map(m => m[1]);
const registered = new Set(handlers);
const migrations = [...read("crates/core/src/storage/migrations.rs")
  .matchAll(/version:\s*(\d+),\s*name:\s*"[^"]+",\s*sql:\s*include_str!\("\.\.\/\.\.\/migrations\/([^"]+)"/g)];
const ordered = migrations.length === parts.sql.length && migrations.length > 0
  && migrations.every(([, n, file], i) => Number(n) === i + 1
      && parseInt(file, 10) === i + 1 && parts.sql[i] === "crates/core/migrations/" + file);
const unregistered = [...calls.keys()].filter(name => !registered.has(name));
console.log(JSON.stringify({
  inventory, ordered, cycles, handlers: handlers.length, distinctHandlers: registered.size,
  distinctCalls: calls.size, dynamic, unregistered,
  noDirectCall: handlers.filter(name => !calls.has(name)),
  outsideApi: [...calls].filter(([, files]) => files.some(f => f !== "src/lib/api.ts")),
}, null, 2));
if (!ordered || !registered.size || registered.size !== handlers.length || unregistered.length) process.exitCode = 1;
