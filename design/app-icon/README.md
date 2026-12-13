# MacCluster app icon

Concept: a hexagonal cluster of linked worker nodes around an orange "M" hub.

- `AppIcon.svg`: 1024px master (824px rounded-square body, macOS icon grid with shadow).
- `AppIcon-small.svg`: simplified variant (no grid, thicker links) used for the 16px and 32px slots so it stays legible in Finder and menus.
- `generate_svgs.py`: generates the SVGs (concept B is the shipped one).
- `build_appiconset.sh master.png outdir`: resizes a rendered 1024px PNG into an `AppIcon.appiconset` with `Contents.json` (needs ImageMagick).

The built set lives in `apps/studio/Resources/Assets.xcassets/AppIcon.appiconset`. The 16x16, 16x16@2x and 32x32 images come from the small variant.
