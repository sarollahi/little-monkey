import { invoke } from "@tauri-apps/api/core";
import type { McpServerEntry } from "../store/mcpStore";

export type BundleValue = string | number | boolean | string[] | null;

/** Mirrors `BundleField` in `src-tauri/src/mcp_bundles.rs`. */
export interface BundleField {
  key: string;
  kind: "string" | "number" | "boolean" | "directory" | "file";
  title: string;
  description: string;
  required: boolean;
  multiple: boolean;
  secret: boolean;
  /** What to fill in first. Never a secret. */
  value: BundleValue;
  /** The keychain still has the secret from the last time. */
  saved: boolean;
  min: number | null;
  max: number | null;
}

export interface BundlePreview {
  path: string;
  sha256: string;
  title: string;
  version: string;
  description: string;
  author: string;
  license: string | null;
  privacyPolicies: string[];
  tools: { name: string; description: string }[];
  moreTools: boolean;
  command: string;
  fields: BundleField[];
  missingProgram: string | null;
  installedVersion: string | null;
}

/** Reads an MCP bundle. Nothing is unpacked or started. */
export const openMcpBundle = (path: string) => invoke<BundlePreview>("mcp_bundle_open", { path });

/** Installs what `openMcpBundle` has described; the backend refuses the file if it has changed since. */
export const installMcpBundle = ({ path, sha256 }: BundlePreview, values: Record<string, BundleValue>) =>
  invoke<McpServerEntry>("mcp_bundle_install", { path, sha256, values });

function isEmpty(value: BundleValue | undefined): boolean {
  return (
    value === null ||
    value === undefined ||
    (typeof value === "string" && value.trim() === "") ||
    (Array.isArray(value) && value.length === 0)
  );
}

/** Whether the required settings are there. Their values are checked by the backend. */
export function isComplete(fields: BundleField[], values: Record<string, BundleValue>): boolean {
  return fields.every((field) => !field.required || field.saved || !isEmpty(values[field.key]));
}

/** What the form starts with. A switch has no third state, so it starts as off. */
export function firstValues(fields: BundleField[]): Record<string, BundleValue> {
  return Object.fromEntries(
    fields.map(({ key, kind, multiple, value }) => {
      if (kind === "boolean") return [key, value === true];
      if (multiple && !Array.isArray(value)) return [key, isEmpty(value) ? [] : [String(value)]];
      return [key, value];
    }),
  );
}
