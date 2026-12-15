# Staging Fine Print

Choose **Actions → Stage a release → Run workflow** on a reviewed revision with green CI.
Supply a stable version such as `0.2.3`. The workflow rejects a reused tag, a leading
`v`, prerelease identifiers and versions at or below the latest reachable stable tag.
The only mode is a dry run. It needs read access, no registry tokens. No tags,
branches or registry entries are created.

## What to inspect

Download **candidate-VERSION** only after all jobs have passed. Unzip the artifact,
then run `sha256sum -c SHA256SUMS` in that directory (on macOS use
`shasum -a 256 -c SHA256SUMS`). The intermediate artifacts are for diagnostics.

* `CHANGELOG.md` identifies the commit and lists changes since the highest reachable
  stable version tag. Review it for breaking changes and migration instructions.
* The run versions the disposable checkout. Its nine Rust packages use exact peer
  versions. `versions.patch` records the candidate Cargo metadata and lock changes.
  The source lock pins yanked Serde 1.0.229. Candidate manifests accept compatible
  versions starting at 1.0.228, and candidate builds lock 1.0.228. The repository
  stays unchanged. Revisit the staging override when changing that source pin.
* The release build verifies the extracted crates independently of workspace
  paths by patching their registry names to sibling archives. Each runner checks
  fresh dependency resolution, then uses the candidate lock for the actual build.
  Each native archive includes the resulting workspace lock.
* Linux x64, Windows x64 and macOS arm64 each get a native archive containing
  `fineprint-cli`, `fineprint-ingest`, `fp-demo`, the C header and shared library,
  plus a framework-dependent .NET demo archive. Extract the native archive with
  `tar xzf` to preserve executable permissions. For Linux, from the extraction
  directory, run `LD_LIBRARY_PATH="$PWD/bin" bin/fp-demo --list`.
  Try `bin/fineprint-cli --db demo.fpdb --decks decks.json --human all` for a
  private turn-by-turn handoff. Use only the synthetic data shipped with the demo.
* `web.tar.gz` contains a static site. Extract it to an empty directory and serve
  over HTTP with the `application/wasm` MIME type. The site runs locally in the
  browser. Keep game state private and transfer control between seats as prompted.

## Using the bindings

Substitute the candidate version in these examples. During staging, use local
paths and package sources. Generic package names will resolve only after a person
has published them.

### Rust

Extract each `.crate` with `tar xzf` in a directory outside the repository.
In the consumer manifest add `fineprint-core = "=0.2.3"` under `[dependencies]`
and add each extracted directory as a path entry under `[patch.crates-io]`,
for example `fineprint-core = { path = "../fineprint-core-0.2.3" }`.
The release workflow generates this table for all nine packages.

```rust
use fineprint_core::api::RulesEngine;

fn main() {
    let _engine = RulesEngine::new();
}
```

### C

Use the archive for your platform. Add `bin` to the include and library
search paths. Link `-lfineprint_ffi` on Linux or macOS and
`fineprint_ffi.dll.lib` on Windows. Keep the shared library on the runtime
loader path and release each result buffer as described in `fineprint.h`.

```c
#include "fineprint.h"
int main(void) {
    struct FpEngine *engine = fp_engine_new();
    if (!engine) return 1;
    fp_engine_free(engine);
    return 0;
}
```

### .NET 10

In a console project run
`dotnet add package FinePrint.Core --version 0.2.3 --source /path/to/candidate`.
The one NuGet package contains all three runtimes. The workflow exercises this
call from a fresh application on each platform.

```csharp
using FinePrint;
using IRulesEngine engine = new RulesEngine();
Console.WriteLine(engine.GetEngineInfo().RulesBaseline);
```

### Node.js and browsers

Run `npm install ./fineprint-wasm-0.2.3.tgz` from the candidate directory.
Use ES modules with Node.js or a bundler that preserves the WASM asset URL.
TypeScript declarations are included.

```js
import init, { RulesEngine } from "@fineprint/wasm";
await init();
const engine = new RulesEngine();
try {
  console.log(engine.getFormats());
} finally {
  engine.free();
}
```

## Publication and licensing

Publication is a human decision under PROCESS P8. After checking package ownership,
hashes, notices and the changelog, a maintainer may tag the exact source commit
and distribute the candidate. Publish Rust dependencies before their consumers.
Start with base, DSL and core, then ingest and bot, bindings, FFI, WASM and CLI.
Use the reviewed versioned manifests when publishing crates. Push the checked
NuGet and npm archives to the corresponding registries. Never upload a package
from a partial run. Discard and restage a failed candidate.

Fine Print code is licensed under **MPL-2.0**. Keep the original notices and
make modified covered source files available under that license. See `LICENSE`.

**Magic: The Gathering** is a trademark of Wizards of the Coast LLC, used only
to describe compatibility. Fine Print is not affiliated with, approved or
endorsed by Wizards of the Coast. Fine Print supplies no official card data.
Clients using third-party card data must check permissions and provide any
required Fan Content Policy disclaimer. Where that policy applies, include the
notice for your client, replacing the bracketed name.

> [Client name] is unofficial Fan Content permitted under the Fan Content Policy.
> Not approved/endorsed by Wizards. Portions of the materials used are property
> of Wizards of the Coast. © Wizards of the Coast LLC.

Obtain legal review and any necessary licenses before commercial distribution
of a product bundling card data.
