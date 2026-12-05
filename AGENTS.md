# Sector-0 Engineering Rules

## Architecture & Layer Isolation
- **Pure simulation crates** (`sector0_data`, `sector0_protocol`, `sector0_vehicle_physics`, `sector0_ballistics`, `sector0_medical`, `sector0_destruct`) MUST NOT depend on `bevy`, `tokio`, or `mcrs_minecraft_server` so they compile cleanly for both the server and future native Rust client.
- **No `mcrs` fork:** Use `PfauLabs/mcrs` as a pinned git dependency (`rev = "0a84dab7ddbb3b2763d9673f8f84b671002da808"`). Never fork or patch `mcrs` internals unless explicitly approved via RFD; use Bevy ECS plugins and `InboundPlayerPacket` / `OutboundPlayerPacket` hooks.

## Safety & Code Discipline
- **No panics in library crates:** `unwrap()`, `expect()`, `panic!()`, and unchecked indexing are forbidden outside `#[cfg(test)]`. Return typed errors and guard against `NaN` / non-finite floats.
- **Protocol contract (`sector0:v1`):** All custom-payload messages on channel `sector0:v1` use versioned big-endian binary encoding with explicit length caps and finite-float validation.

## Domain Conventions
- **Coordinates:** `16 u = 1 m` (1 block), forward `-Z`, right `+X`, up `+Y`, model bottom at `y = 0`.
- **Visual aesthetic:** Strict pixel-art / voxel Minecraft aesthetic only. No photorealistic meshes, textures, or decals.

## Testing & Git Workflow
- Follow TDD: write failing tests first, implement minimally, verify before claiming completion.
- Run `cargo test --workspace` (using pinned `nightly-2026-09-02`) before every push.
- Work on feature branches and integrate to `HRM6996/Sector-0` `main` via PR/merge after review and passing checks.
