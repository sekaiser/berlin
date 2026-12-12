# Paper illustration visual specification

## Visual lineage

Paper combines warm paper, dark evergreen typography, and terracotta highlights. Technical previews use sparse ink drawing with precise physical forms, a few pale fills and fine diagonal hatching. The study vignette uses richer watercolour and ink.

The bundled technical anchors are transparent raster exports of Berlin's existing editorial illustrations. The desk reference is a separately generated study concept. Use these for style conditioning. Their subject matter is illustrative and exact technical facts come from the article.

| Reference | Use | Observed style |
|---|---|---|
| [Coordination](visuals/coordination.png) | Architecture and component relationships | Block forms in shallow isometric perspective, fine hatching, thin connections, warm accent on a focal surface. |
| [Durable recovery](visuals/durable-recovery.png) | Durable progression and recovery | Front-facing document, cylindrical storage, directed arrows and a restrained circular gesture. |
| [Telemetry gauge](visuals/telemetry-gauge.png) | Observation, flow and constraints | Mechanical instrument, clear horizontal silhouette, selective hatching, small warm accent. |
| [Desk vignette](visuals/desk-vignette.webp) | Explicitly requested environmental or personal artwork | Richer watercolour and ink, natural materials, warm light and a cutout composition. |

## Technical editorial vignette

- Use clean, slightly hand-drawn evergreen ink contours. Prefer single, confident strokes with subtle variation and recognisable objects with a clear physical relationship.
- Use shallow isometric or oblique construction for mechanisms when it helps. An orthographic side or front view suits a sequence or instrument.
- Hatch a selected face or the ground beneath the subject with fine parallel diagonal strokes. Use restrained crosshatching when needed. Leave pale faces largely open. Local ground strokes should fade into negative space. Blurred shadows, rendered lighting and rectangular texture fields break the Paper treatment.
- Keep arrows, connections, ticks and controls meaningful and optically aligned. Avoid repeated round-corner boxes and decorative detail.

| Role | Target |
|---|---|
| Paper surface or flat matte fallback | `#FAF7EF` |
| Dark ink | `#273B32`, with deeper green-black as needed |
| Accent anchor | `#94492F` |
| Light terracotta shades | `#C36B40` and `#E5B493` |
| Warm ivory faces | Pale warm off-white |
| Quiet sage faces | `#D9E1D2` or similar muted green-grey |
| Neutral secondary strokes | Warm or evergreen-grey derived from ink |

The palette guides the drawing. Silhouette and linework lead, with terracotta identifying one meaningful control, threshold, boundary or operation.

### Framing and semantics

Prefer a horizontal composition around 3:2 or 16:9 when appropriate to the mechanism. Start with 5–10% clear padding and adjust for the spread of hatch marks. Preserve the full subject at preview and header sizes. Keep the canvas transparent or use an approved flat Paper fallback. Keep captions in the host HTML.

Use source-grounded names, cardinalities, values, protocols, and labels only when needed. If a sequence would falsely imply that an unresolved effect can be replayed safely, depict a verification boundary or retained-state relationship instead. Prefer no text. Avoid miniature labels, decorative numbers, invented pseudo-code and legends.

Reject dark dashboard imagery, glossy 3D icons, stock corporate scenes, multi-panel infographics, science-fiction networks, decorative gears, distressed engraving, faux antique paper, bright icon palettes, lettering, frames, logos and watermarks.

## Watercolour study vignette

Use for explicitly requested study scenes, desks, books or deliberately richer object vignettes. Use warm wood, olive and forest greens, ochre, cream and terracotta. Pair fine ink detail with subtle watercolour granulation within objects and natural warm light. Suggest a setting with a few meaningful objects and a clean silhouette on transparency. If retention is requested, reuse the exact existing asset.

## Asset quality and review

- Aim for a native master at least about 1024 px wide for a header. Follow the site's actual responsive image conventions. In their absence, consider only useful widths among 320, 640 and 960 px. Preserve aspect ratio and avoid upscaling. Compare WebP derivatives visually with the alpha-capable master. Start with quality 85–90 and full-quality alpha, and use higher quality or lossless encoding when needed.
- Check the composite on the Paper background and on a contrasting ground for fringing, clipped subject, opaque matte, baked-in checkerboard, or unintended loss of pale fills and hatching. Use genuine alpha or a controlled mask when feasible.
- At about 260 px wide the relationships should read without miniature labels. Compare line weight, hatch density, accent, palette and sparseness with the reference at a matched size.
- Require fidelity to the source, a clear focal relationship, legible thumbnail, seamless framing, separation from technical figures, and sound canvas, alpha and encoding. Reuse an approved asset for repeated views of the same article.
