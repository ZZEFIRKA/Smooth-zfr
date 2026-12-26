# Upstream 0.6.0 language catalogs

Source checkpoint, not a release. Exact catalog blobs from [Smooth by fursonek
and its contributors, f8599a83](https://github.com/fursonek/smooth/tree/f8599a83c7216d11eca02cb884f4af203839281f/crates/core/src/lang)
are imported unmodified under `crates/core/src/lang/`: English, Czech,
German, Spanish, French, Italian, Hungarian, Polish, Portuguese, Vietnamese,
Turkish, Russian, Japanese, Simplified Chinese, Traditional Chinese and Korean.

The source is GPL-3.0, as in upstream's
[license](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/LICENSE).
The fork retains the exact identical root LICENSE blob
`f288702d2fa16d3cdf0035b15a9fcbc552cd88e7`, existing Smooth attribution,
and all current RU/PL translations; no catalog claims new authorship.
Upstream instructions for contributors: [Languages](https://github.com/fursonek/smooth/blob/f8599a83c7216d11eca02cb884f4af203839281f/CONTRIBUTING.md#languages).

## Preservation and scope

- Existing `crates/core/src/pl.txt` (757 unique keys, blob `29b55924e17032447ac4c8bdfbb7e2b2f073269b`) and `ru.txt`
  (1017 unique keys, blob `0fc7ad69aafeaf54953f0a867b2653f83546c8ba`) are byte-identical.
  They override the upstream catalog keys, including 158 conflicting Russian
  translations and one conflicting Polish translation. Existing Polish/Russian
  plural forms and Russian duration spacing remain exact.
- The upstream catalogs contain 525 shared text keys and eight plural entries
  per translated language. Together with the preserved overlays, Russian has
  1044 distinct text keys, Polish 792. New languages use English for fork-only
  strings not yet translated; this is not a claim of full fork localization.
- The typed `Lang` preference still serializes the existing `auto`, `en`, `pl`
  and `ru` codes exactly. It adds each new code and a script-specific
  `zh-cn`/`zh-tw` selection. The existing responsive language dropdown
  (not a new settings page) uses the upstream native-language names.
- Locales carry date, percent, plural and duration metadata and quick-add
  words; current inputs still recognise English, Polish and Russian,
  with the chosen language and installed keyboard languages added.
  The strict quick-add parser is coordinated separately; regional calculator
  decimal style is not altered by the selected display language.
- Runtime language is global; standalone core unit tests use isolated
  thread-local selection and typed-language masks. Locale lookup is coherent
  for each translated string/date. Windows UI language discovery, actual CJK
  glyph fallback/IME input, and native Settings rendering remain integration
  checks, not claims of hardware testing in this package.
