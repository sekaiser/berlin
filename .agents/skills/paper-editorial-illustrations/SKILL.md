---
name: paper-editorial-illustrations
description: Generate, revise, or review standalone illustrations in the Paper engineering notebook style for technical article previews, article headers, guides, tutorials, presentations, and engineering essays. Use for hand-drawn technical vignettes, conceptual engineering illustrations, and consistent notebook artwork. Keep explanatory diagrams and existing technical figures separate.
---

# Paper editorial illustrations

Create precise technical ink drawings on warm paper for Sebastian Kaiser's engineering notebook. Use sparse terracotta highlights and restrained diagonal hatching.

## Source and style

- Read the article title, abstract or introduction, and the sections that explain its distinctive decision, mechanism, or tension. Write the visual thesis in one sentence before choosing a composition.
- Read [the visual specification](references/visual-style.md) and inspect the relevant bundled images. Attach one or two to a reference-capable generator as style inputs. Draw a new subject from the article.
- Read [prompt recipes and examples](references/prompt-recipes.md) for generation and targeted revision.
- Default to the sparse technical editorial vignette. Reserve the richer watercolour study vignette for an explicitly requested personal, introductory, or environmental scene.

## Compose and generate

1. Show one principal idea with two to four tangible forms or a single simple mechanism. Use a component arrangement, short sequence, comparison of physical paths, or instrument metaphor as the source warrants. Use fine dark ink contours, precise geometry, selective hatching, quiet ivory and sage, and restrained burnt-orange or terracotta emphasis.
2. Keep the artwork borderless and self-contained, with open negative space and a readable silhouette at 220–340 px wide. Prefer no text. Where a label is essential, use a short exact term grounded in the source.
3. Check what the drawing implies. A recovery gesture can suggest unconditional retry and a single controller block can suggest a single authority. Preserve the source's constraints and keep architecture diagrams, execution traces, benchmarks, and proofs in their own figures.
4. Ask for genuine transparency. Where the generator lacks alpha support, use a flat warm ivory ground compatible with `#FAF7EF`. Exclude frames, background panels, faux paper photographs, heavy shadows, glossy rendering, and website UI.
5. Prefer image generation for new hand-drawn work and visual edits. Use deterministic SVG for explicitly requested vector editability or exact geometry, or when generation is unavailable and vector art is acceptable. Describe any fallback accurately. If no suitable creation tool is available, deliver the grounded prompt and composition with the limitation.

## Inspect and deliver

- Review the actual render against the references at a matched size. Inspect the artwork at about 260 px wide and at header size. Check meaning, focal hierarchy, contour weight, hatching, palette, legibility, unwanted lettering, and clipped or opaque edges. Refine specific defects and preserve approved aspects of the composition.
- Inspect alpha on the Paper background and a contrasting ground. Retain the approved native master. Encode web derivatives after approval or when final optimization is requested. Prefer transparent WebP for raster web delivery and PNG for an alpha-capable master. Preserve proportions and avoid upscaling.
- Give the asset a stable descriptive filename and short accurate alternative text when it conveys information. Follow the host component's accessibility contract for decorative duplicates.
- Reuse the same artwork wherever the same article appears. Give articles with distinct theses distinct compositions. Preserve existing exact artwork when retention is requested.
- For Berlin, read the publishing project's `AUTHORING.md`. Put the image alongside the article attachments and register it with `BERLIN_PREVIEW`, `BERLIN_PREVIEW_ALT`, and `BERLIN_PREVIEW_SIZE` in the Org source. Use the existing Org export and site build. Check the header, homepage preview where featured, Notes index, and applicable tag listings. Keep body figures, unrelated content, styles, and generated publication files out of the authored change.

Complete the work when the standalone deliverable reads at preview size, matches the reference family, and preserves source meaning. Report format, dimensions, and any derivatives or limits in fidelity or verification.
