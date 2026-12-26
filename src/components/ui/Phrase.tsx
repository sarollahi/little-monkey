import { Fragment, type ReactNode } from "react";

/** A translated text with elements in it: `{{command}}` in the text becomes
 * `parts.command`, wherever the language puts it. */
export function Phrase({ text, parts }: { text: string; parts: Record<string, ReactNode> }) {
  return (
    <>
      {text.split(/\{\{(\w+)\}\}/).map((piece, index) => (
        <Fragment key={index}>{index % 2 === 1 ? parts[piece] : piece}</Fragment>
      ))}
    </>
  );
}
