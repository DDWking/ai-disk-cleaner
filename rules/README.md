# Declarative Environment & App Rule Packs (`rules/`)

This directory holds **external declarative rule packs** (JSON / YAML) loaded at runtime by `DP1 (IEntityGraphEngine)` and copied alongside the application binary on build.

## Why External Rule Packs?
- Decouples environment knowledge (apps, dev toolchains, AI/ML caches, IM data layouts) from C# recompilation.
- Prevents unsafe "name-only" matching by requiring explicit **structural anchors** (`nextTo`, `contains`, `envResolver`, `ownerCommand`, `registryKey`).
- Explicitly separates **`safeSubs`** (regenerable caches/logs/updaters) from **`protectSubs`** (chat databases, user media, credentials, active runtimes) — eliminating null-subpath misclassifications.
- Enforces **`neverBlanket`** rules for shared stores and irreproducible assets (e.g., Yarn Berry PnP cache, Cargo `registry/src`, `~/.nuget/packages`, HuggingFace/Ollama/Torch model weights, Git worktrees).

## Schema
All packs conform to [`schema/rule-pack.schema.json`](./schema/rule-pack.schema.json).

## Public Repo Hygiene
Never place machine-specific usernames, account IDs, or private paths inside any rule pack. Use normalized placeholders or dynamic environment resolvers (`TEMP`, `GOCACHE`, `GOMODCACHE`, `UV_CACHE_DIR`, `HF_HOME`, `OLLAMA_MODELS`).
