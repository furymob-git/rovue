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
  value: unknown;
  edited: boolean;
  locked: boolean;
  tags: string[];
  options?: string[];
  editor?: string;
  editable?: boolean;
  readOnlyReason?: string;
}

export interface SchemaResponse {
  ClassName: string;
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
