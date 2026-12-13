# Releasing gna

A release is the `gna` binary for four targets, on the GitHub release of a tag. Nothing goes to crates.io, PyPI or npm (COLLIERY-I-0712).

## Targets

| Target | OS and CPU |
|---|---|
| `x86_64-apple-darwin` | macOS, Intel |
| `aarch64-apple-darwin` | macOS, Apple silicon |
| `x86_64-unknown-linux-musl` | Linux, x86_64 (static) |
| `aarch64-unknown-linux-musl` | Linux, arm64 (static) |

Each release has `gna-<version>-<target>.tar.gz` for each target (`gna`, `LICENSE`, `README.md`) and `SHA256SUMS`.

## Make a release

1. Set the new version in `[workspace.package]` of `Cargo.toml`. Change it once for each release.
2. Run `cargo check` so that `Cargo.lock` gets the new version, and run the tests.
3. Commit both files, and push to `main`.
4. Tag the commit with `v` and the version, and push the tag:

   ```sh
   git tag v0.1.0
   git push origin v0.1.0
   ```

The tag starts the `Release` workflow (`.github/workflows/release.yml`). It:

1. Stops when the tag is not `v` and the version of `Cargo.toml` (`scripts/release-version.sh`).
2. Builds `gna` for each target, runs `gna --version` on the runner, and checks that the Linux binaries are static.
3. Packs the tarballs, writes `SHA256SUMS`, and creates the GitHub release with them.

There is no approval step: the tag publishes.

## Try the workflow without a release

Run the workflow by hand: Actions, `Release`, "Run workflow", or:

```sh
gh workflow run release.yml --ref main
```

A run by hand does steps 2 and 3 but creates no release. The files are in the run's artifact `release`.

## Yank a bad release

Delete the release and its tag:

```sh
gh release delete v0.1.0 --cleanup-tag --yes
```

The install script then installs the release before it. Fix the problem, and release a new version. Do not use the version of the deleted release again: a user can have its files already.
