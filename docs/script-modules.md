# Script modules

A game's entry script can split its code into modules: the `.luau` files in
the entry script's directory and below it. The entry and any module load
another module with `require` and a path relative to their own file:

```luau
-- scripts/main.luau
local Terrain = require("./world/terrain")   -- scripts/world/terrain.luau
local Shared = require("./shared")           -- scripts/shared.luau

-- scripts/world/terrain.luau
local Shared = require("../shared")
local M = {}
function M.height(x: number): number return x * Shared.scale end
return M
```

## Rules

- A path starts with `./` or `../` and is relative to the requiring file. The
  `.luau` extension is implied, and `name/init.luau` answers for `name`. A path
  never leaves the entry script's directory (`SCRIPT_REQUIRE_PATH`).
- A module runs once per VM; every later `require` returns the same value. It
  must return exactly one non-nil value (`SCRIPT_MODULE_RETURN`).
- A cycle fails and names it (`SCRIPT_REQUIRE_CYCLE: a.luau -> b.luau -> a.luau`)
  instead of handing out a half-built table. Pass what two modules share into a
  third one.
- Errors point at the module's own file and line, for example
  `scripts/world/terrain.luau:12`.
- Modules share the VM's globals and its determinism guards; they are game code
  like the entry script, not a separate sandbox.

## Types

`game check --types` analyzes the entry script, and luau-analyze follows its
`require`s, so a module's exported types and return value are checked where
they are used. Declare shared types in a module with `export type` and refer to
them through the required value (`Terrain.Cell`).

A tool may write the entry script from sources of its own and leave it in a form
that has lost its types: bundled, minified, or split up to fit Luau's limits.
Name the typed text it started from in `project.unone.json`, and the type check
reads that instead:

```json
"entry_script": "scripts/main.luau",
"types_script": "types/main.luau"
```

Keep it outside the entry script's folder, where every `.luau` file is part of
the game.

## Hosts

A project on disk reads its modules when it loads, so hot reload sees changed
modules too. A host project payload carries them as `script_modules`, a map from
path relative to the entry script's directory to source text; development
exports write it.

A production Web export and a native (Windows, Android) export precompile every
module, like the entry script, with the target player's exact compiler
settings: optimization 2, and type information only when that runtime was built
with native codegen. The export ships one file,
`content/script-modules.luaubc`, holding each module's chunk back to back in
path order, and declares it in place of `script_modules`:

```json
"script_module_bytecode": {
  "source": "script-modules.luaubc",
  "format": "<same compiler identity as script_bytecode>",
  "byte_length": 18342,
  "modules": {"shared.luau": 412, "world/terrain.luau": 17930},
  "encoding": "zlib"
}
```

Both bytecode files are stored zlib-compressed (`"encoding": "zlib"`), because
static hosts send a file of unknown type uncompressed and bytecode shrinks to
about a third. `byte_length` and the module lengths count the bytecode itself.
Hosts stage the file as it is; core inflates it and checks it inflates to
exactly `byte_length`. A declaration without `encoding` means plain bytecode.

The player stages the file beside the payload as `unone:script-module-bytecode`
(hosts list what to stage with `HostProject::staged_files` or, on the Web,
`payloadDataSources`) and splits it by those lengths; `require` then loads a module's chunk instead of
compiling its source. Admission rejects a different compiler
(`SCRIPT_BYTECODE_INCOMPATIBLE`); a file or module lengths that do not match, an
empty chunk or a chunk holding a compile error (`SCRIPT_BYTECODE_INVALID`); a
payload declaring both forms; and staged bytes without a declaration. Developer
and preview players load module source only (`SCRIPT_BYTECODE_UNSUPPORTED`).
Bytecode keeps line information, so a module's runtime error names the same
file and line as source does.

Every `.luau` file under the entry script's directory is compiled, whether the
game requires it at start, later, or never; a file that does not compile fails
the export with `SCRIPT_COMPILE_FAILED` and its path. Development Web exports
keep source; there is no development native export.
