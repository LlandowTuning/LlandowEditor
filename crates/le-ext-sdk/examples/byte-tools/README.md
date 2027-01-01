# Byte tools

An optional WebAssembly plugin for LlandowEditor interface 1, revision 6.
It reads the current bytes locally and writes results to the plugin console.
It needs only `image.read` and `log`. It makes no edits or network requests.

## Try it

Open **Plugins → Install package…** and choose `byte-tools.ltplugin`.
Choose **Install**, then select **Byte tools** in the plugin manager.
Review **Required permissions** and choose **Enable** to approve both
permissions together. This local plugin needs no account or sign-in.

With a project open, choose **Plugin tools** and select **Byte tools**.
Its buttons analyse the current selection, or the whole file when nothing
is selected. Choose **Disable** in the plugin manager to stop the plugin.

| Group | Command | Result |
| --- | --- | --- |
| Frequency | Count zeros | Count and percentage of `0x00` bytes |
| Frequency | Common bytes | Up to five values in descending frequency, breaking ties by lowest byte value |
| Patterns | Longest run | Length, value and absolute file offset of the first longest run of identical bytes |

A gap between selected ranges breaks a run. For the synthetic bytes
`00 00 FF FF FF 00 07 08`, expect three zeros (37.50%) and a longest run
of three `FF` bytes at offset `0x00000002`.

## Build and test

Run from the repository root with Rust and `wasm32-unknown-unknown` installed.
The build writes `byte_tools.wasm` beside the manifest. Choose a fresh output
path when packaging again.

```sh
cargo test --locked --manifest-path crates/le-ext-sdk/examples/byte-tools/Cargo.toml
cargo build --locked -p le-ext --bin le-plugin
target/debug/le-plugin build crates/le-ext-sdk/examples/byte-tools
target/debug/le-plugin check crates/le-ext-sdk/examples/byte-tools
target/debug/le-plugin pack crates/le-ext-sdk/examples/byte-tools --out target/byte-tools.ltplugin
```

See the [plugin guide](../../../../docs/PLUGINS.md) for the ribbon schema and
the `le-plugin test` command.
