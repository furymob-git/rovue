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
  properties?: Record<string, JsonSchemaNode>;
  items?: JsonSchemaNode;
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

/**
 * Completion for the JSON-Schema node addressed by `contextKeys`.
 *
 * A node with `properties` yields its keys; a node with `enum` yields its
 * allowed values; an array node is followed into `items`, because a cursor
 * inside a `tree:` entry means the entry's keys, not the array itself. Unknown
 * context returns nothing instead of throwing: completion must never be able to
 * break the editor.
 */
export function schemaCompletions(
  schema: JsonSchemaNode,
  contextKeys: readonly string[]
): CompletionSpec[] {
  const node = resolveSchemaNode(schema, contextKeys);
  if (!node) return [];

  if (node.enum) {
    return node.enum.map((item) => ({
      label: describeValue(item),
      kind: 'value' as const,
      documentation: node.description,
      detail: 'allowed value'
    }));
  }

  if (node.properties) {
    const properties = node.properties;
    return Object.keys(properties)
      .filter((key) => !contextKeys.includes(key))
      // A deprecated key is still accepted on read, but suggesting it would be
      // telling the user to write something Rovue stopped writing.
      .filter((key) => !(properties[key] as JsonSchemaNode | undefined)?.deprecated)
      .map((key) => {
        const property: JsonSchemaNode = properties[key] ?? {};
        const detail = describeDefault(property);
        return {
          label: key,
          kind: 'key' as const,
          insertText: `${key}:`,
          documentation: property.description ?? property.type,
          ...(detail ? { detail } : {})
        };
      });
  }

  return [];
}

function resolveSchemaNode(
  schema: JsonSchemaNode,
  contextKeys: readonly string[]
): JsonSchemaNode | undefined {
  let node: JsonSchemaNode | undefined = schema;

  for (const key of contextKeys) {
    if (!node) return undefined;
    // Explicit type: the schema node type is self-referential, so inference
    // here would be circular.
    const next: JsonSchemaNode | undefined = node.properties?.[key];
    if (!next) return undefined;
    // A cursor inside an array entry means the entry's own keys.
    node = next.type === 'array' && next.items ? next.items : next;
  }

  return node;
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

/**
 * Schema path of a cursor: the enclosing top-level key, plus any nested key on
 * the way down. `mode:` inside a `tree:` entry therefore completes the mode
 * enum, while a blank line inside that entry completes the entry's own keys.
 */
export function contextKeysForLines(lines: readonly string[], cursorLine: number): string[] {
  const nested: string[] = [];

  for (let line = cursorLine; line >= 0; line--) {
    const text = lines[line] ?? '';
    const trimmed = text.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;

    const match = trimmed.match(/^([A-Za-z_][A-Za-z0-9_]*|-[A-Za-z0-9_]+)\s*:/);
    if (!match) continue;

    const indentation = text.length - text.trimStart().length;
    if (indentation === 0) {
      return [match[1], ...nested];
    }
    nested.unshift(match[1]);
  }

  return nested;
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
