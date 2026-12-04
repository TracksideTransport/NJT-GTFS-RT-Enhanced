# Releasing the container image

The image is `ghcr.io/tracksidetransport/njt-gtfs-rt-enhanced`, multi-arch (`linux/amd64` and
`linux/arm64`), published by `.github/workflows/release.yml`. It follows the registry, tag scheme
and native per-platform build of
[Amtrak-GTFS-RT](https://github.com/TracksideTransport/Amtrak-GTFS-RT/blob/main/.github/workflows/release.yml),
without that repository's SBOM, vulnerability-scan and provenance-attestation gates.

**Publishing needs Soham's explicit go-ahead for that specific tag.** Pushing a `vX.Y.Z` tag starts
the release and pushes the image. Agents never push a tag or run the release workflow on their own
(see `AGENTS.md`). No image has been published yet.

## Tag scheme

| Git tag | Image tags written |
| --- | --- |
| `vX.Y.Z` | `ghcr.io/tracksidetransport/njt-gtfs-rt-enhanced:X.Y.Z`, `:X.Y`, `:latest` |

`X.Y.Z` is meant to stay on one build: a re-run for a version that already exists fails if the
platform digests differ. `X.Y` and `latest` move to each new release.

## Steps

1. **Prepare.** Open a release pull request that sets `version` in the workspace `Cargo.toml`
   (currently `0.1.1`; the examples below use `v0.1.0`, the first release). In the same pull request, move
   the `[Unreleased]` entries in [CHANGELOG.md](CHANGELOG.md) under a new `[X.Y.Z] - YYYY-MM-DD`
   heading, dated the day you will tag, and add its compare link at the bottom. Merge it once CI
   (`ci`) and the image build (`Image`) are green.
2. **Tag, only with Soham's go-ahead.** From the merged `main`:
   ```bash
   git checkout main && git pull
   git tag -a v0.1.0 -m "v0.1.0"
   git push origin v0.1.0
   ```
3. **Watch the release.** `gh run watch --workflow release.yml` (or the Actions tab). The jobs are
   *Resolve release tag*, *Build and smoke-test linux/amd64*, *Build and smoke-test linux/arm64*,
   and *Publish multi-arch manifest and GitHub Release*.
4. **Make the package public (first release only).** A new GHCR package is private. In the
   organisation's Packages, open `njt-gtfs-rt-enhanced`, then Package settings, and change the
   visibility to public (the Amtrak image is public). Until then only signed-in pulls work.
5. **Check.**
   ```bash
   docker buildx imagetools inspect ghcr.io/tracksidetransport/njt-gtfs-rt-enhanced:0.1.0
   docker pull ghcr.io/tracksidetransport/njt-gtfs-rt-enhanced:0.1.0
   ```
   The GitHub Release `v0.1.0` carries `image-release.txt` with the manifest and both platform
   digests, and attaches `docker-compose.yml`.

## Recovery

If a release stops partway, re-run it from `main` with **Run workflow** and the existing tag
(`workflow_dispatch`). Platform images are pushed by digest, so a re-run builds new digests; a
version tag that already exists with different digests is refused rather than moved. If the
release failed before the publish job, nothing is tagged and a re-run is safe.

## What the workflows do

- `.github/workflows/image.yml` runs on pull requests and `main` that touch the image inputs. It
  builds both platforms on native runners and smoke-tests `/healthz` with no NJ Transit
  credentials, so it makes no NJ Transit call. It never logs in to a registry.
- `.github/workflows/release.yml` runs on a `vX.Y.Z` tag push. It builds and pushes each platform
  by digest, smoke-tests the pushed digest, joins both into one manifest list tagged `X.Y.Z`,
  `X.Y` and `latest`, and creates the GitHub Release.
