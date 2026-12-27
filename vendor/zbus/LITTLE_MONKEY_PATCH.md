# Correction of RUSTSEC-2026-0724

This directory is the source of `zbus` 5.19.0 from crates.io, covered by the
included upstream MIT license, without its examples, tests and benchmarks.

A message whose header has a field or a flag that `zbus` does not know made it
stop reading from the D-Bus connection, although the specification asks for the
unknown part to be ignored. Upstream corrected this in 6.9.0 only
([z-galaxy/zbus#2251](https://github.com/z-galaxy/zbus/pull/2251)), and ended
5.x. `tauri-plugin-opener` and `tauri-plugin-single-instance` still need 5.x.

Little Monkey changes only how a message is received:

- `src/message/unknown.rs` is new. It clears unknown flags and takes unknown
  header fields out of the bytes of a message.
- `src/connection/socket/mod.rs` calls it for each message, before anything
  decodes the header.

Upstream's own correction is a change of the header parser that 6.x has and 5.x
does not. Letting the decoder of 5.x ignore the fields would not be enough: it
would still decode their values, and end the connection at a file descriptor
that is missing or at variants nested too deeply.

`src-tauri/tests/unknown_dbus_headers.rs` tests it.

## When to remove it

Remove this directory and the `zbus` line under `[patch.crates-io]` as soon as
both plugins use `zbus` 6, and move the app's own code to it as well
([tauri-apps/plugins-workspace#3716](https://github.com/tauri-apps/plugins-workspace/issues/3716)).

Until then, look at new notices about `zbus` by hand, at
<https://rustsec.org/packages/zbus.html>: `cargo audit` skips every crate that
does not come from crates.io, so it says nothing about this copy.
