# Reconciliation and release handoff

The replacement feature series starts at exact public Smooth-zfr `v1.8.3`
(`a296e11fce60621751fd75f61d91586f23d10f18`). It is not a merge of
the withdrawn `v1.9.0` tree. See the [upstream review ledger](NEXT-1.9-UPSTREAM-REVIEW.md)
for ported, redundant and deferred 0.7.1 work. The module impact map lives
outside the repository and does not replace exact source, tree and test
verification.

Review refs retain 1.8.3 application version metadata and are not releases. In
particular, the staged rollback is inactive in this version. At the start of
this review the rejected main/tag pointed to `ac0a466f6d317bbd178e325506678aeff189b94e`.
The owner asked to keep the tag. Do not repoint or delete it, publish a
replacement asset at that version, or force-push main.

After explicit release approval, first re-read live main, the stable release,
and the existing tag. Compare any intervening changes separately. Prepare an
ordinary fast-forwardable reconciliation commit retaining current main as
first parent and the accepted review as its audit parent. Its source tree
must be the independently checked review tree, except separately reviewed
release version, changelog and packaging requirements. Do not combine source
trees by choosing the rejected side's settings, layout or startup loaders.
Pick a fresh version/tag approved by the owner; do not silently reuse the
withdrawn version number. Re-bind the dormant rollback compatibility matrix
only for the approved release's exact version, and retest the actual
published artifact and downgrade on a disposable standard Windows client.

Before publication, verify no previously disabled widget or retained user
choice is reset, no protected branch or tag is moved unexpectedly, and no
private Files code ships in the stable artifact. Validate real dual-screen
fullscreen/input and Spotify independently of hosted fixtures. The existing
1.8.3 install and user profile remain untouched by the review workflow. A
synthetic or hosted green job is not consent to install or publish.
