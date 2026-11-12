import { MetaResponse, PropertyDescriptor, RovueNode, SchemaResponse } from './model';

/**
 * Comparing properties uses one CLI read per instance; past this many the
 * panel would spawn more processes than a person can usefully edit at once.
 */
export const MAX_SHARED_SELECTION = 20;

export interface SelectionEntry {
  node: RovueNode;
  schema: SchemaResponse;
  meta: MetaResponse;
}

/** The class names shared by a multi-selection, for the panel's subtitle. */
export function selectionLabel(entries: SelectionEntry[]): string {
  const classes = [...new Set(entries.map((entry) => entry.schema.ClassName || entry.node.className))];
  if (classes.length === 1) return `${classes[0]} × ${entries.length}`;
  const shown = classes.slice(0, 3).join(', ');
  return classes.length > 3 ? `${shown} +${classes.length - 3} more` : shown;
}

/**
 * Intersects the selected instances' schemas. A row survives only when every
 * instance declares the same property with the same type, editor and category;
 * values that disagree are marked `mixed` so the panel never shows one
 * instance's value as if it applied to all of them.
 */
export function combineSelections(entries: SelectionEntry[]): {
  schema: SchemaResponse;
  meta: MetaResponse;
} {
  const first = entries[0];
  const properties: Record<string, PropertyDescriptor> = {};
  const saved: Record<string, unknown> = {};

  for (const [key, base] of Object.entries(first.schema.Properties)) {
    let common = true;
    let writable = base.readOnly !== true && base.locked !== true && base.editable !== false;
    let reason = base.readOnlyReason;
    let optionsDiffer = false;

    for (const entry of entries.slice(1)) {
      const other = entry.schema.Properties[key];
      if (
        !other ||
        other.type !== base.type ||
        other.editor !== base.editor ||
        other.category !== base.category
      ) {
        common = false;
        break;
      }
      if (other.readOnly === true || other.locked === true || other.editable === false) {
        writable = false;
      }
      if (!reason && other.readOnlyReason) reason = other.readOnlyReason;
      if (JSON.stringify(other.options ?? []) !== JSON.stringify(base.options ?? [])) {
        optionsDiffer = true;
      }
    }
    if (!common) continue;

    const values = entries.map((entry) => {
      const explicit = entry.meta.Properties?.[key];
      return explicit !== undefined ? explicit : entry.schema.Properties[key].value;
    });
    const shared = values.every((value) => valueEquals(value, values[0]));
    // A reference points at a specific instance, and the class name differs by
    // definition, so neither has one honest value to show for a group.
    const perInstance = base.editor === 'instance' || base.type === 'Instance' || key === 'ClassName';

    const descriptor: PropertyDescriptor = { ...base };
    if (shared && !perInstance) {
      descriptor.value = values[0];
      if (entries.some((entry) => entry.meta.Properties?.[key] !== undefined)) {
        saved[key] = values[0];
      }
    } else {
      descriptor.mixed = true;
    }
    if (perInstance) {
      descriptor.readOnly = true;
      descriptor.readOnlyReason = 'Select one instance to change this value.';
    }
    if (!writable || optionsDiffer) {
      descriptor.readOnly = true;
      descriptor.readOnlyReason = optionsDiffer
        ? "The selected instances do not share this property's options."
        : reason || 'Not writable on every selected instance.';
    }
    properties[key] = descriptor;
  }

  return {
    schema: { ...first.schema, ClassName: 'Multiple', Properties: properties },
    meta:
      Object.keys(saved).length > 0
        ? { ClassName: 'Multiple', Properties: saved }
        : { ClassName: 'Multiple' }
  };
}

export function valueEquals(left: unknown, right: unknown): boolean {
  if (left === right) return true;
  if (Array.isArray(left) || Array.isArray(right)) {
    return (
      Array.isArray(left) &&
      Array.isArray(right) &&
      left.length === right.length &&
      left.every((value, index) => valueEquals(value, right[index]))
    );
  }
  if (left && right && typeof left === 'object' && typeof right === 'object') {
    const a = left as Record<string, unknown>;
    const b = right as Record<string, unknown>;
    const keys = Object.keys(a);
    return (
      keys.length === Object.keys(b).length &&
      keys.every((key) => Object.prototype.hasOwnProperty.call(b, key) && valueEquals(a[key], b[key]))
    );
  }
  return false;
}
