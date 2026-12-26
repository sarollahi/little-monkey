/**
 * The files that an installed app will download as its next update, checked with
 * the key that every installed app has built in.
 *
 * An app that gets a wrong update refuses it: src-tauri/src/updater_attack_tests.rs
 * attacks the real updater with changed files and foreign signatures. This is the
 * other half. A release that was signed with another key, or whose files were
 * changed after they were signed, has to stop here and not on everybody's
 * computer.
 */
import { createHash, createPublicKey, generateKeyPairSync, sign, verify } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { basename, join } from "node:path";

const RELEASES = "https://github.com/sarollahi/little-monkey/releases/download/";
/** The start of every Ed25519 public key in the format that Node reads. */
const SPKI = Buffer.from("302a300506032b6570032100", "hex");

const decoded = (text) => Buffer.from(text, "base64");
const lines = (text) => decoded(text).toString("utf8").split("\n");

/**
 * Checks a signature of minisign the way the updater does. Returns what is wrong
 * with it, or nothing. Without `file`, only the signature's own comment is checked.
 */
export function problemWithSignature(publicKey, signature, file) {
  const key = decoded(lines(publicKey)[1] ?? "");
  const [, first = "", comment = "", last = ""] = lines(signature);
  const own = decoded(first);
  if (key.length !== 42 || own.length !== 74 || !comment.startsWith("trusted comment: ")) return "is not a signature";
  if (!own.subarray(2, 10).equals(key.subarray(2, 10))) return "is from another key";
  const pinned = createPublicKey({ key: Buffer.concat([SPKI, key.subarray(10)]), format: "der", type: "spki" });
  const value = own.subarray(10);
  const about = Buffer.concat([value, Buffer.from(comment.slice("trusted comment: ".length))]);
  if (!verify(null, about, pinned, decoded(last))) return "has a changed comment or is from another key";
  if (file === undefined) return undefined;
  // "ED" signs the digest, the older "Ed" the file.
  const signed = own.subarray(0, 2).toString("latin1") === "ED" ? createHash("blake2b512").update(file).digest() : file;
  return verify(null, signed, pinned, value) ? undefined : "does not belong to this file";
}

/** A key and what it signs, for the control and the tests. */
export function testSigner(id = "attack!!") {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(SPKI.length);
  const text = (...parts) => Buffer.from(`${parts.join("\n")}\n`).toString("base64");
  const packed = (algorithm, bytes) => Buffer.concat([Buffer.from(algorithm + id, "latin1"), bytes]).toString("base64");
  return {
    publicKey: text("untrusted comment: test", packed("Ed", raw)),
    sign(file, comment = "timestamp:1\tfile:app") {
      const value = sign(null, createHash("blake2b512").update(file).digest(), privateKey);
      const about = sign(null, Buffer.concat([value, Buffer.from(comment)]), privateKey);
      return text("untrusted comment: test", packed("ED", value), `trusted comment: ${comment}`, about.toString("base64"));
    },
  };
}

const listed = (problems) => (problems.length > 0 ? problems.join(", ") : undefined);

export const UPDATE_CHECKS = [
  {
    name: "ship an update that the built-in key does not accept",
    run({ entries, folder, publicKey }) {
      const checked = new Map();
      return listed(
        entries.flatMap(([system, { url, signature }]) => {
          const name = basename(decodeURIComponent(new URL(url).pathname));
          const path = join(folder, name);
          if (!existsSync(path)) return [`${system}: ${name} is not in this release`];
          // Several systems share a file, and one can have hundreds of megabytes.
          const both = `${name} ${signature}`;
          if (!checked.has(both)) checked.set(both, problemWithSignature(publicKey, signature, readFileSync(path)));
          return checked.get(both) ? [`${system}: the signature of ${name} ${checked.get(both)}`] : [];
        }),
      );
    },
  },
  {
    name: "send the app somewhere else for its update, or to another version",
    run: ({ entries, manifest, version }) =>
      listed([
        ...(manifest.version.replace(/^v/, "") === version ? [] : [`it offers ${manifest.version} in the release of ${version}`]),
        ...entries.flatMap(([system, { url }]) =>
          [`${RELEASES}${version}/`, `${RELEASES}v${version}/`].some((start) => url.startsWith(start)) ? [] : [`${system}: ${url}`],
        ),
      ]),
  },
];

/** Knows a right signature from a wrong one, or the checks above mean nothing. */
function control() {
  const [signer, other, file] = [testSigner(), testSigner(), Buffer.from("update")];
  const signature = signer.sign(file);
  if (problemWithSignature(signer.publicKey, signature, file)) throw new Error("a right signature is refused");
  if (!problemWithSignature(signer.publicKey, signature, Buffer.from("Update"))) throw new Error("a changed file is accepted");
  if (!problemWithSignature(other.publicKey, signature, file)) throw new Error("another key is accepted");
}

/** `folder` holds what the release has to download, with its `latest.json`. */
export function updateFiles(folder, { publicKey, version } = {}) {
  return {
    name: "Update files",
    attacks: UPDATE_CHECKS,
    control,
    start() {
      if (!folder) return { skip: "no files of a release were given (--artifacts)" };
      if (!existsSync(join(folder, "latest.json"))) return { skip: "these files have no latest.json, so no app gets them as an update" };
      const config = JSON.parse(readFileSync(new URL("../../../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
      const manifest = JSON.parse(readFileSync(join(folder, "latest.json"), "utf8"));
      const entries = Object.entries(manifest.platforms ?? {});
      if (entries.length === 0) throw new Error("latest.json offers no update for any system");
      return { folder, manifest, entries, publicKey: publicKey ?? config.plugins.updater.pubkey, version: version ?? config.version };
    },
  };
}
