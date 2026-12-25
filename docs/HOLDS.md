# Dependency holds

A dependency held below its newest release is recorded here with the reason, the date it started and the date it is
next reviewed; a pin with no entry is a defect. CireSnave's standing rule is every dependency on its most recent
version, so each hold is temporary.

| Dependency | Held at | Newest | Where | Reason | Since | Review by | Upstream |
|---|---|---|---|---|---|---|---|
| `vite` | `~8.3.8` (an `overrides` entry) | 8.4.5 | `worker/package.json`, `spike/rust/package.json` | Under 8.4.5 the Worker tests (`vitest` with `@cloudflare/vitest-plugin`) cannot load the `.wasm` file. | 2026-12-23 | 2027-01-06, or sooner on a new `vite` or `@cloudflare/vitest-plugin` release | Not filed: the cause is not isolated (vite or the plugin), and no minimal reproduction exists yet. File against whichever owns it once one does. |

Cargo holds: none. All 28 direct registry dependencies are at the newest stable release on crates.io (checked
2026-12-24); `generic-array` 0.14.7 and `matchit` 0.8.4 are transitive and move with their parents.
