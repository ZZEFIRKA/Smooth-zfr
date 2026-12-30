# Reconciliation and release handoff

The replacement feature series starts at exact public Smooth-zfr `v1.8.3`
(`a296e11fce60621751fd75f61d91586f23d10f18`). It is not a merge of
the withdrawn `v1.9.0` tree. See the [upstream review ledger](NEXT-1.9-UPSTREAM-REVIEW.md)
for ported, redundant and deferred 0.7.1 work. The module impact map lives
outside the repository and does not replace exact source, tree and test
verification.

Feature review refs retain 1.8.3 application version metadata. The separate
1.9.1 preparation ref changes packaging and the reviewed rollback source
version; it does not publish or install a release. At the start of this
review the rejected main/tag pointed to `ac0a466f6d317bbd178e325506678aeff189b94e`.
The owner asked to keep the tag. Do not repoint or delete it, publish a
replacement asset at that version, or force-push main.

After explicit release approval, first re-read live main, the stable release,
and the existing tag. Compare any intervening changes separately. Prepare an
ordinary fast-forwardable reconciliation commit retaining current main as
first parent and the accepted review as its audit parent. Its source tree
must be the independently checked review tree, except separately reviewed
release version, changelog and packaging requirements. Do not combine source
trees by choosing the rejected side's settings, layout or startup loaders.
The owner chose `v1.9.1` and asked that the old `v1.9.0` tag remain unchanged.
The metadata branch binds the rollback compatibility row to 1.9.1 alone.
Verify the exact peeled tag commit and tree, the uploaded x64 asset size,
GitHub digest and provenance before publishing the draft as latest. Retest
the exact rollback on a disposable standard Windows client.

Before publication, verify no previously disabled widget or retained user
choice is reset, no protected branch or tag is moved unexpectedly, and no
private Files code ships in the stable artifact. Validate real dual-screen
fullscreen/input independently of hosted fixtures. The owner confirmed the
Spotify correction in the preceding private build; confirm the new build
retains it. Do not publish until a real hidden Discord client confirms its
mute/deafen state changes without taking focus. The existing 1.8.3 install
and user profile remain untouched by the review workflow. Hosted synthetic
tests alone do not authorize an install or establish release readiness.
