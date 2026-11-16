/**
 * Pure helpers for the `rovue.yaml` and `meta.yaml` language features.
 *
 * This module imports nothing on purpose. `editors/vscode/tests/*.js` load the
 * compiled `dist` output in plain Node where `vscode` does not exist, and the
 * extension has no YAML dependency by design. Everything here works on plain
 * strings and on the JSON-shaped data the CLI already emits, so completion
 * lists and squiggle placement stay unit-testable without an editor.
 */

export interface JsonSchemaNode {
  type?: string;
  description?: string;
  default?: unknown;
  enum?: unknown[];
  /** Typical values the schema cannot enumerate (for example `depth: 0`). */
  examples?: unknown[];
  properties?: Record<string, JsonSchemaNode>;
  items?: JsonSchemaNode;
  $ref?: string;
  oneOf?: JsonSchemaNode[];
  anyOf?: JsonSchemaNode[];
  allOf?: JsonSchemaNode[];
  definitions?: Record<string, JsonSchemaNode>;
  /** Accepted on read, never written: completion leaves it out. */
  deprecated?: boolean;
}

export interface CompletionSpec {
  label: string;
  detail?: string;
  documentation?: string;
  insertText?: string;
  /** `key` inserts a new `name:` line, `value` replaces the current scalar. */
  kind: 'key' | 'value';
}

export interface SchemaCompletionOptions {
  /**
   * The cursor sits after the `:` of a key, not on a fresh line below it.
   * Keys of an object branch are then skipped when the node also accepts a
   * scalar value: `models: ` completes `rbxm`/`false`, not `format:`, which
   * would produce `models: format:`.
   */
  valuePosition?: boolean;
}

/**
 * Completion for the JSON-Schema node addressed by `contextKeys`.
 *
 * A node with `properties` yields its keys; a node with `enum`, `examples` or a
 * boolean branch yields its allowed values; an array node is followed into
 * `items`, because a cursor inside a `tree:` entry means the entry's keys, not
 * the array itself. Unknown context returns nothing instead of throwing:
 * completion must never be able to break the editor.
 */
export function schemaCompletions(
  schema: JsonSchemaNode,
  contextKeys: readonly string[],
  writtenKeys: readonly string[] = [],
  options: SchemaCompletionOptions = {}
): CompletionSpec[] {
  const node = resolveSchemaNode(schema, contextKeys);
  if (!node) return [];

  const resolved = derefSchema(node, schema);
  const items: CompletionSpec[] = schemaValueItems(resolved, schema).map((item) => ({
    label: describeValue(item),
    kind: 'value' as const,
    documentation: resolved.description,
    detail: 'allowed value'
  }));

  // A union such as `depth: 1 | all` has its values on one branch and its keys
  // (or none) on another; both belong in the same list. In value position the
  // keys stay out when there are values, so a scalar shorthand is not mixed
  // with a block that would be written on the next line.
  if (options.valuePosition && items.length > 0) return items;

  const properties = schemaProperties(resolved, schema);
  items.push(
    ...Object.keys(properties)
      .filter((key) => !contextKeys.includes(key) && !writtenKeys.includes(key))
      // A deprecated key is still accepted on read, but suggesting it would be
      // telling the user to write something Rovue stopped writing.
      .filter((key) => !(derefSchema(properties[key] ?? {}, schema) as JsonSchemaNode).deprecated)
      .map((key) => {
        const property: JsonSchemaNode = derefSchema(properties[key] ?? {}, schema);
        const detail = describeDefault(property);
        return {
          label: key,
          kind: 'key' as const,
          insertText: `${key}:`,
          documentation: property.description ?? property.type,
          ...(detail ? { detail } : {})
        };
      })
  );
  return items;
}

/**
 * Values declared by the node or by any branch of its union: explicit enums,
 * documented examples (a bounded integer such as `depth`), and booleans, which
 * have no enum to enumerate but are closed.
 */
function schemaValueItems(node: JsonSchemaNode, root: JsonSchemaNode): unknown[] {
  const values: unknown[] = [];
  const add = (item: unknown): void => {
    if (!values.includes(item)) values.push(item);
  };
  for (const branch of unionBranches(node, root)) {
    for (const item of branch.enum ?? []) add(item);
    for (const item of branch.examples ?? []) add(item);
    if (branch.type === 'boolean') {
      add(true);
      add(false);
    }
  }
  return values;
}

/** Resolve one `$ref` (and any chain of them) against the document root. */
function derefSchema(node: JsonSchemaNode, root: JsonSchemaNode, depth = 0): JsonSchemaNode {
  if (!node.$ref || depth > 20) return node;
  const name = node.$ref.replace(/^#\/(?:definitions|components\/schemas)\//, '');
  const target = root.definitions?.[name];
  return target ? derefSchema(target, root, depth + 1) : node;
}

/** The branches of a union, flattened one level. */
function unionBranches(node: JsonSchemaNode, root: JsonSchemaNode): JsonSchemaNode[] {
  const direct = derefSchema(node, root);
  const branches: JsonSchemaNode[] = [direct];
  for (const branch of [...(direct.oneOf ?? []), ...(direct.anyOf ?? []), ...(direct.allOf ?? [])]) {
    branches.push(derefSchema(branch, root));
  }
  return branches;
}

/** `items` when the node (or one of its union branches) is an array. */
function arrayItems(node: JsonSchemaNode, root: JsonSchemaNode): JsonSchemaNode | undefined {
  for (const branch of unionBranches(node, root)) {
    if (branch.type === 'array' && branch.items) return derefSchema(branch.items, root);
    const nested = [...(branch.oneOf ?? []), ...(branch.anyOf ?? [])];
    for (const candidate of nested) {
      const items = arrayItems(candidate, root);
      if (items) return items;
    }
  }
  return undefined;
}

/** Enter an array property, or keep the object/union node itself. */
function enterSchema(node: JsonSchemaNode, root: JsonSchemaNode): JsonSchemaNode {
  return arrayItems(node, root) ?? derefSchema(node, root);
}

/** Keys declared by the node or by any object branch of its union. */
function schemaProperties(
  node: JsonSchemaNode,
  root: JsonSchemaNode
): Record<string, JsonSchemaNode> {
  const properties: Record<string, JsonSchemaNode> = {};
  for (const branch of unionBranches(node, root)) {
    for (const [key, value] of Object.entries(branch.properties ?? {})) {
      if (!(key in properties)) properties[key] = value;
    }
  }
  return properties;
}

function resolveSchemaNode(
  schema: JsonSchemaNode,
  contextKeys: readonly string[]
): JsonSchemaNode | undefined {
  let node: JsonSchemaNode | undefined = schema;

  for (const key of contextKeys) {
    if (!node) return undefined;
    node = derefSchema(node, schema);
    // Explicit type: the schema node type is self-referential, so inference
    // here would be circular.
    let next: JsonSchemaNode | undefined = node.properties?.[key];
    if (!next) {
      // The key may belong to an object branch of a union.
      next = schemaProperties(node, schema)[key];
    }
    if (!next) return undefined;
    // A cursor inside an array entry means the entry's own keys; a union that
    // is an array on one branch resolves the same way.
    node = enterSchema(next, schema);
  }

  return node ? enterSchema(node, schema) : undefined;
}

/**
 * The default is what a user most wants to know at a key, so it wins the
 * detail line; the declared type is the second-best hint.
 */
function describeDefault(property: JsonSchemaNode): string | undefined {
  if (property.default !== undefined) return `default: ${describeValue(property.default)}`;
  return property.type;
}

export interface TextRange {
  start: number;
  end: number;
}

/**
 * Offset to a line/character position the way an editor counts: lines split on
 * `\n`, characters from the start of the line. CRLF files land on the right
 * column without special-casing, because the `\r` belongs to the previous line.
 */
export function positionForOffset(
  text: string,
  offset: number
): { line: number; character: number } {
  const clamped = Math.max(0, Math.min(offset, text.length));
  const before = text.slice(0, clamped);
  const line = before.split('\n').length - 1;
  return { line, character: clamped - (before.lastIndexOf('\n') + 1) };
}

/** The range of an anchor inside a document, or undefined when it is absent. */
export function rangeForAnchor(text: string, anchor: string | undefined): TextRange | undefined {
  if (!anchor) return undefined;
  return findAnchor(text, anchor);
}

interface KeyLine {
  key: string;
  /** Column the key starts at, so a `- key:` shares its entry's indentation. */
  column: number;
  /** Column of the `:` that ends the key, for key-versus-value positions. */
  colon: number;
  sequence: boolean;
}

function leadingSpaces(text: string): number {
  return text.length - text.trimStart().length;
}

/**
 * Indentation of the block the cursor is editing, taken from the cursor line
 * itself. An editor auto-indents a new line inside `tree:` to the entry level,
 * so the spaces are already there; a line dedented to column 0 is a top-level
 * key. Guessing from unrelated neighbouring lines used to turn a top-level line
 * added after a `tree:` block into another entry key.
 */
function cursorIndent(
  lines: readonly string[],
  cursorLine: number,
  current: KeyLine | undefined
): number {
  if (current) return current.column;
  return leadingSpaces(lines[cursorLine] ?? '');
}

/** The key a line declares, tolerating the `- ` of a YAML sequence entry. */
function keyAtLine(text: string): KeyLine | undefined {
  if (!text.trim() || text.trim().startsWith('#')) return undefined;
  const match = text.match(/^(\s*)(-\s*)?(\$?[A-Za-z_][A-Za-z0-9_-]*)\s*:/);
  if (!match) return undefined;
  return {
    key: match[3],
    column: match[1].length + (match[2]?.length ?? 0),
    colon: match[0].length - 1,
    sequence: Boolean(match[2])
  };
}

/**
 * Whether `character` sits in the value of the key on `line` (after its `:`)
 * rather than on the key itself. Editing the key must keep the sibling key
 * list; completing after `mode:` must offer the enum instead.
 */
export function isValuePosition(line: string, character: number): boolean {
  const info = keyAtLine(line);
  return info !== undefined && character > info.colon;
}

/**
 * Schema path of a cursor: the enclosing top-level key, plus any nested key on
 * the way down. `mode:` inside a `tree:` entry therefore completes the mode
 * enum, while a blank line inside that entry completes the entry's own keys.
 *
 * Only ancestors are returned. Earlier siblings (the `src:` above a cursor
 * adding `target:`) are not part of the path, and a `- item:` line is an entry,
 * not a key below one.
 *
 * With `cursorCharacter`, the current key is part of the path only when the
 * cursor is after its `:` (a value position). Editing or completing the key
 * itself keeps the parent path, so a top-level `root:` line offers the other
 * top-level keys instead of nothing.
 */
export function contextKeysForLines(
  lines: readonly string[],
  cursorLine: number,
  cursorCharacter?: number
): string[] {
  const path: string[] = [];
  const current = keyAtLine(lines[cursorLine] ?? '');
  let anchor = cursorIndent(lines, cursorLine, current);

  if (current) {
    const valuePosition = cursorCharacter === undefined || cursorCharacter > current.colon;
    // On a sequence line (`- src:`) the key belongs to the entry, so its value
    // is only reachable when the cursor really is after the colon. Without a
    // character the line is treated as the entry itself, which is what the key
    // list needs when a new entry starts.
    if (valuePosition && (!current.sequence || cursorCharacter !== undefined)) {
      path.push(current.key);
    }
    anchor = current.column;
  }

  for (let line = cursorLine - 1; line >= 0; line--) {
    const info = keyAtLine(lines[line] ?? '');
    if (!info) continue;
    if (info.column < anchor) {
      path.unshift(info.key);
      anchor = info.column;
    }
  }

  return path;
}

/**
 * Keys already written in the block the cursor sits in.
 *
 * `contextKeysForLines` answers "where am I" (ancestors only); this answers
 * "what is already here" (siblings), which is what stops a completion list
 * from offering `target` on the line below `target:`. A sequence entry and its
 * sibling keys share the column of the key after `- `, so they group together.
 */
export function writtenKeysForLines(lines: readonly string[], cursorLine: number): string[] {
  const current = keyAtLine(lines[cursorLine] ?? '');
  const column = cursorIndent(lines, cursorLine, current);
  const keys = new Set<string>();
  for (let line = 0; line < lines.length; line++) {
    if (line === cursorLine) continue;
    const info = keyAtLine(lines[line] ?? '');
    if (info && info.column === column) keys.add(info.key);
  }
  return [...keys];
}

/** Slashes to a single form and drops a trailing separator, for comparison. */
function normalizePathForCompare(value: string): string {
  return value.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
}

/**
 * The project root that owns `filePath`, or undefined when the file sits
 * outside every root. This is the scope gate for instance completion: a
 * `meta.yaml` only belongs to a Rovue project when a discovered root contains
 * it, so a folder that is not a Rovue project never gets a completion list.
 *
 * Pure string logic, so the rule is unit-testable without the editor. Windows
 * separators are normalized and the comparison is case-insensitive the way the
 * platform's filesystem is; the root itself is not its own instance file.
 */
export function owningProjectRoot(
  roots: readonly string[],
  filePath: string
): string | undefined {
  const file = normalizePathForCompare(filePath);
  if (!file) return undefined;

  for (const root of roots) {
    const base = normalizePathForCompare(root);
    if (!base || file === base) continue;
    if (file.startsWith(`${base}/`)) return root;
  }

  return undefined;
}

/**
 * The property whose value the cursor sits in, or undefined on a key position.
 *
 * A cursor after the `:` of an indented `Name: value` line is in value
 * position, so completion answers with that property's enum items. A cursor on
 * the key, on a line without a colon, or at the top level stays a key position
 * and keeps the normal key list.
 */
export function propertyValueAtCursor(line: string, character: number): string | undefined {
  const match = line.match(/^(\s+)([^:#]+?):(.*)$/);
  if (!match) return undefined;
  const colonIndex = match[1].length + match[2].length;
  if (character <= colonIndex) return undefined;
  return match[2].trim();
}

export function describeValue(value: unknown): string {
  if (typeof value === 'string') return value;
  if (value === null) return 'null';
  if (typeof value === 'object') return JSON.stringify(value);
  return String(value);
}

/** Character offsets of the first literal `anchor` in `text`, when present. */
export function findAnchor(text: string, anchor: string): { start: number; end: number } | undefined {
  if (!anchor) return undefined;
  const index = text.indexOf(anchor);
  if (index < 0) return undefined;
  return { start: index, end: index + anchor.length };
}

export interface MetaPropertyLine {
  name: string;
  value: string;
  /** Character offset of the entry name inside the document. */
  offset: number;
}

export interface MetaDocument {
  classAnchor?: string;
  properties: MetaPropertyLine[];
  attributes: MetaPropertyLine[];
  tags: MetaPropertyLine[];
}

/**
 * Small indentation-aware scanner for the `meta.yaml` shape.
 *
 * The extension never becomes a second YAML engine: it only needs to know which
 * keys are already written, where they are, and which section is open, so it
 * can place a squiggle and stop offering a property that is already set.
 */
export function parseMetaDocument(text: string): MetaDocument {
  const document: MetaDocument = { properties: [], attributes: [], tags: [] };
  let section: 'properties' | 'attributes' | 'tags' | undefined;
  let cursor = 0;

  for (const rawLine of text.split('\n')) {
    const line = rawLine.endsWith('\r') ? rawLine.slice(0, -1) : rawLine;
    const lineStart = cursor;
    cursor += rawLine.length + 1;

    const trimmed = line.trim();
    if (trimmed === '' || trimmed.startsWith('#')) continue;

    const indentation = line.length - line.trimStart().length;
    if (indentation === 0) {
      const topLevel = line.match(/^([A-Za-z]+):\s*(.*?)\s*$/);
      section = undefined;
      if (!topLevel) continue;
      const key = topLevel[1];
      const value = unquote(topLevel[2]);
      if (key === 'ClassName' && value) document.classAnchor = value;
      if (key === 'Properties') section = 'properties';
      if (key === 'Attributes') section = 'attributes';
      if (key === 'Tags') section = 'tags';
      continue;
    }

    if (!section) continue;

    if (section === 'tags') {
      const item = line.match(/^\s*-\s*(.*?)\s*$/);
      const value = unquote(item ? item[1] : trimmed);
      if (value) {
        document.tags.push({ name: value, value, offset: lineStart + Math.max(line.indexOf(value), 0) });
      }
      continue;
    }

    const entry = line.match(/^\s+([^:#]+?):\s*(.*?)\s*$/);
    if (!entry) continue;
    const name = entry[1];
    const offset = lineStart + Math.max(line.indexOf(name), 0);
    const parsed: MetaPropertyLine = { name, value: unquote(entry[2]), offset };
    if (section === 'properties') document.properties.push(parsed);
    else document.attributes.push(parsed);
  }

  return document;
}

export interface MetaSchemaProperty {
  type?: string;
  value?: unknown;
  /**
   * False when the CLI has no authoritative default for this property. The
   * editor then says nothing about a default instead of repeating a value it
   * cannot vouch for: only Studio knows what a fresh instance holds.
   */
  defaultKnown?: boolean;
  readOnly?: boolean;
  deprecated?: boolean;
  hidden?: boolean;
  /**
   * Enum items of an enum-typed property, in the same order as `get --schema`.
   * Absent when the property is not enum-typed: completion then never invents a
   * value, it just has none to offer.
   */
  options?: string[];
}

export interface MetaSchema {
  className?: string;
  properties?: Record<string, MetaSchemaProperty>;
  classes?: string[];
}

/**
 * Completion for one `meta.yaml` context.
 *
 * An empty `contextKeys` offers the top-level keys; `ClassName` offers the
 * creatable classes the CLI reported; `Properties` offers only the valid
 * properties that are not written yet, so the list shrinks as the file fills
 * up. Attributes are free-form and tags come from the project, not the schema.
 *
 * `valueProperty` names the property whose value the cursor sits in (see
 * `propertyValueAtCursor`): when present the call answers with that property's
 * enum items instead of keys, so a value position is never offered a key list.
 */
export function metaCompletions(
  document: MetaDocument,
  schema: MetaSchema,
  contextKeys: readonly string[],
  valueProperty?: string
): CompletionSpec[] {
  if (valueProperty) {
    return propertyValueCompletions(valueProperty, schema);
  }

  const context = contextKeys[0];

  if (!context) {
    return [
      { label: 'ClassName', kind: 'key', insertText: 'ClassName: ', documentation: 'Roblox ClassName of this instance. Defaults to Folder.' },
      { label: 'Name', kind: 'key', insertText: 'Name: ', documentation: 'Roblox name when it differs from the folder name (duplicate siblings or unsafe characters).' },
      { label: 'Properties', kind: 'key', insertText: 'Properties:', documentation: 'Reflected properties, written alphabetically.' },
      { label: 'Attributes', kind: 'key', insertText: 'Attributes:', documentation: 'Free-form Roblox attributes.' },
      { label: 'Tags', kind: 'key', insertText: 'Tags:', documentation: 'CollectionService tags.' }
    ];
  }

  if (context === 'ClassName') {
    return (schema.classes ?? []).map((className) => ({
      label: className,
      kind: 'value' as const,
      detail: schema.className === className ? 'current' : undefined
    }));
  }

  if (context === 'Properties') {
    const written = new Set(document.properties.map((property) => property.name.toLowerCase()));
    return Object.keys(schema.properties ?? {})
      .filter((name) => !written.has(name.toLowerCase()))
      // Hidden and deprecated properties are still accepted on read, but
      // suggesting them would tell the user to write what Studio hides or
      // what Rovue stopped writing.
      .filter((name) => {
        const property = schema.properties?.[name];
        return !property?.hidden && !property?.deprecated;
      })
      .sort((left, right) => left.localeCompare(right))
      .map((name) => {
        const property: MetaSchemaProperty = schema.properties?.[name] ?? {};
        return {
          label: name,
          kind: 'key' as const,
          insertText: `${name}: `,
          detail: propertyDetail(property),
          documentation: propertyDocumentation(property)
        };
      });
  }

  return [];
}

/**
 * Values a property accepts, resolved by name. Only what the schema actually
 * allows is returned: `options` are the enum items the CLI reported, booleans
 * fall back to `true`/`false`, and anything else yields nothing rather than a
 * guessed value.
 */
function propertyValueCompletions(name: string, schema: MetaSchema): CompletionSpec[] {
  const properties = schema.properties ?? {};
  const key = Object.keys(properties).find(
    (candidate) => candidate === name || candidate.toLowerCase() === name.toLowerCase()
  );
  if (!key) return [];
  const property = properties[key];

  if (property.options && property.options.length > 0) {
    return property.options.map((option) => ({
      label: option,
      kind: 'value' as const,
      detail: 'allowed value',
      documentation: property.type
    }));
  }

  if (property.type === 'boolean') {
    return [
      { label: 'true', kind: 'value', detail: 'boolean' },
      { label: 'false', kind: 'value', detail: 'boolean' }
    ];
  }

  return [];
}

/**
 * The detail line for a property key: its declared type, and a read-only note
 * when Studio refuses to edit it. The entry is still offered, because Rovue
 * reads it, but the note says why the value is not the interesting part.
 */
function propertyDetail(property: MetaSchemaProperty): string | undefined {
  const parts: string[] = [];
  if (property.type) parts.push(property.type);
  if (property.readOnly) parts.push('read-only in Studio');
  return parts.length > 0 ? parts.join(' · ') : undefined;
}

function propertyDocumentation(property: MetaSchemaProperty): string {
  const parts: string[] = [];
  if (property.type) parts.push(property.type);
  const knowsDefault = property.defaultKnown === true && property.value !== null && property.value !== undefined;
  if (knowsDefault) parts.push(`default ${describeValue(property.value)}`);
  if (property.readOnly) parts.push('read-only in Studio');
  if (property.deprecated) parts.push('deprecated');
  if (property.hidden) parts.push('not browsable in Studio');
  return parts.join(' · ');
}

function unquote(value: string): string {
  return value.trim().replace(/^['"]|['"]$/g, '');
}
