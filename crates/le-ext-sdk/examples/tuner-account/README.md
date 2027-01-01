# Browser sign-in and private plugin delivery

This example lets a tuning company list plugins available to each signed-in
customer. The editor opens the approval page, stores the session and presents
each selected package for review. The plugin asks for network access to one
host and permission to write a display name to the console. It reads no ECU
files, maps, machine identifiers or settings.

`tuner.example.com` is a placeholder. The tests use synthetic HTTP responses.
They run without a server, browser or account.

## Run the example

From the repository root, run the tests with the Rust dependencies cached.

```sh
cargo test --offline --locked --manifest-path crates/le-ext-sdk/examples/Cargo.toml -p tuner-account --lib
```

Build for WebAssembly with the `wasm32-unknown-unknown` target installed.

```sh
cargo build --locked --release --target wasm32-unknown-unknown --manifest-path crates/le-ext-sdk/examples/Cargo.toml -p tuner-account
```

Place `plugin.toml` and the resulting
`crates/le-ext-sdk/examples/target/wasm32-unknown-unknown/release/tuner_account.wasm`
together in a development folder under the editor's plugins folder. Choose
**Rescan** in **Plugins**. The manifest uses interface 1, revision 6, with
`mode = "browser"`, `status = true` and `delivery = true` under `[account]`.

Select the plugin in **Plugins** and read **Required permissions**.
**Enable** approves network and console access together. Choose **Sign in**
to run **Show signed-in account**, browse packages or download one for
review. Each of these features needs an active session. To end the session,
choose **Sign out**. Use **Disable** to stop the plugin.

The offline `le-plugin test` command refuses plugins requesting `net`.
Use `le-plugin check` to validate this example without running it, and
the Rust tests above to exercise its simulated service.

## Connect your own service

Give your plugin its own stable ID and name. Replace `hosts` in the manifest
and `API` and `APPROVAL` in `src/lib.rs` together. Rebuild, rescan and
review the new permissions before enabling the updated plugin. Implement
the following example API using HTTPS on the declared host.
The approval page is the only place customers enter their account details.

| Request | Expected response |
| --- | --- |
| `POST /v1/device/start` with `{}` | HTTP 200 with `{"resume":"sample-flow","user_code":"DEMO-ABCD"}` |
| `POST /v1/device/poll` with `{"resume":"sample-flow"}` | HTTP 202 while waiting, 403 for refusal, 410 for expiry, or 200 with `{"session":"fixture","name":"Example workshop","expires_in":3600}` |
| `GET /v1/account` | HTTP 200 for a current session or 401 to request another sign-in |
| `GET /v1/packages` | HTTP 200 with the customer's available packages |
| `GET /v1/packages/{id}` | HTTP 200 with `{"package":"<base64 of the complete .ltplugin archive>"}` |
| `POST /v1/logout` | Revoke the session and return HTTP 204 |

On **Sign in**, the editor opens `https://tuner.example.com/activate` once
and shows the user code. Ask the customer to sign in on that page, enter
the displayed code and approve the device. Use separate, short-lived,
single-use values for the displayed code and the private poll handle.
Expire unapproved requests after five minutes. The example polls every
five seconds. The editor stops when the user cancels or after ten minutes.

Issue a session only after approval. Return its lifetime in seconds.
The editor keeps the session in the operating system's credential store.
The last four requests use the SDK's bearer header. Check the customer's
entitlements on **both** the list and download requests. Never include the
session or private poll handle in URLs, logs or user-facing errors.
Sign-out calls the backend once and the editor forgets its local session
even if that request fails.

## Offer packages

Return one entry per plugin ID. For example, a catalogue with one offer
has this shape. Replace the illustration's digest with the actual SHA-256
of the complete ZIP archive.

```json
{
  "packages": [{
    "id": "example-dyno",
    "name": "Dyno",
    "version": "1.2.3",
    "sha256": "abababababababababababababababababababababababababababababababab"
  }]
}
```

Keep the list within 128 entries and 256 KiB. The ID, name and version
should match the packaged manifest. The complete HTTP response body must
fit within 8 MiB, so keep archives below 6 MiB to allow for base64 and the
JSON envelope. The editor compares the downloaded bytes with the offered
digest before showing the package for review. Users choose which packages
to install. Each downloaded plugin has its own **Enable** action covering
all of its required permissions. The supplier's approval and sign-in stay
with the supplier.
