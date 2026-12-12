# Qenlo landing page

The site at https://a3ro-dev.github.io/qenlo/ is a Vue 3 + Vite app. The benchmark numbers come from `src/data/exact.json`, a copy of the tables in [docs/results-2026-12-12-exact-filtered.md](../docs/results-2026-12-12-exact-filtered.md).

```sh
cd site
npm ci
npm run dev      # local preview
npm run build    # writes dist/
```

`.github/workflows/pages.yml` builds this folder and adds the docs, legal pages, benchmark paper and `llms.txt` files next to it before deploying, so those URLs stay where they were.

The dithered art uses the engine from [Dither UI](https://dither-ui.com/) by Sasha Fortel (MIT, see `src/dither-kit/LICENSE`).
