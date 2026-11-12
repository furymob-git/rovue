export interface TreeRecord {
  Name: string;
  ClassName: string;
  IsDir?: boolean;
  HasInitScript?: boolean;
  ChildCount?: number;
  Path?: string;
}

export interface PropertyDescriptor {
  type: string;
  category: string;
  /** Sorting rank of `category`, from Studio's Properties plugin. */
  categoryRank?: number;
  /** The class that declares the property, e.g. `BasePart` for `Part.Size`. */
  owner?: string | null;
  /** Global row order, so the panel reproduces Studio's row sequence. */
  order?: number;
  /** Studio's own verdict: `Permits.Write` is nil. */
  readOnly?: boolean;
  /** Studio's own verdict: the General tab lists this row. */
  visible?: boolean;
  value: unknown;
  edited: boolean;
  locked: boolean;
  tags: string[];
  options?: string[];
  editor?: string;
  editable?: boolean;
  readOnlyReason?: string;
  /** Set when the row only exists in the debug alias view. */
  serializationAlias?: boolean;
  /** Set for a key the project holds but the class does not declare. */
  custom?: boolean;
  /** Where the row's visibility/writability came from. */
  provenance?: 'live' | 'dump' | 'bundled' | string;
}

/** One section of Studio's General tab, in presentation order. */
export interface SchemaSection {
  name: string;
  rank: number;
}

export interface SchemaResponse {
  ClassName: string;
  /** `General` groups by category; `All` is one flat alphabetical list. */
  Tab?: 'General' | 'All' | string;
  /** Studio build the catalogue was captured from. */
  StudioVersion?: string;
  /** `live` for a running-Studio snapshot, `dump` for an API dump, else `bundled`. */
  Provenance?: 'live' | 'dump' | 'bundled' | string;
  Sections?: SchemaSection[];
  Properties: Record<string, PropertyDescriptor>;
}

export interface MetaResponse {
  ClassName: string;
  Properties?: Record<string, unknown>;
  Attributes?: Record<string, unknown>;
  Tags?: string[];
}

export interface RovueNode {
  id: string;
  uri: string;
  parent?: RovueNode;
  readonly isRoot?: boolean;
  readonly isProjectRoot?: boolean;
  /** A source root that is itself a Roblox instance (it has a meta.yaml). */
  readonly isInstanceRoot?: boolean;
  readonly hidden?: boolean;
  readonly hasInitScript?: boolean;
  name: string;
  className: string;
  runContext?: string;
  hasChildren: boolean;
  childrenLoaded: boolean;
  children?: RovueNode[];
}

/**
 * The property editor only needs identity and display data. Never send a full
 * RovueNode to a webview: parent and children form a circular graph.
 */
export interface WebviewNode {
  id: string;
  uri: string;
  name: string;
  className: string;
  runContext?: string;
  hasChildren: boolean;
  parentName: string;
}

export function toWebviewNode(node: RovueNode): WebviewNode {
  return {
    id: node.id,
    uri: node.uri,
    name: node.name,
    className: node.className,
    runContext: node.runContext,
    hasChildren: node.hasChildren,
    parentName: node.parent?.hidden ? 'Workspace' : node.parent?.name || 'Workspace'
  };
}
