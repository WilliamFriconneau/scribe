# Preparing the import of a bank statement

`classer_releve.py` turns a bank export (.xlsx or CSV) into one CSV per category, in the format
that the Finances page import can read (`Date;Libellé;Montant`, signed amounts).

- Internal transfers (to savings, between accounts) are excluded: they are not expenses.
- Categories come from `regles-categories.json` (generic rules). Person-specific rules (local shops,
  names, accounts) stay in a file outside the repository, passed with `--regles-perso`, with the same shape
  (`interne` and `categories`).
- The page import applies one category per pass: one pass per produced file.

Test: `python3 -m unittest test_classer_releve.py` in this folder.

## Robustus exercise catalogue

`catalogue_exercices.py` prepares a base from three local JSON files.

- `--ancien` receives the typed columns of the base and all its rows under `{"columns": [...], "rows": [...]}`. Each row contains `values` and, if available, `id` and `created_at`.
- `--wger` receives the full snapshot of [exerciseinfo](https://wger.de/api/v2/exerciseinfo/?limit=1000). The script prefers a credited French translation, then a credited English translation. The source and license of the entry and its text are kept.
- `--free-exercise-db` receives [exercises.json](https://raw.githubusercontent.com/yuhonas/free-exercise-db/main/dist/exercises.json). The dataset completes wger with missing names. Its rows carry the dataset credit and the [Unlicense](https://github.com/yuhonas/free-exercise-db/blob/main/LICENSE) license.
- `--sortie` creates the preparation file. Images and videos remain in their sources.

Matching is done on a unique name after normalization. The copy keeps the name, settings and active state of each original row. The report counts rows without a unique match. Check them in the copy before loading. Source and license links remain in the typed columns with attribution.

For a test instance, `--charger URL_MCP --espace ESPACE --cle-fichier FICHIER` creates then fills the base in batches. If "Banque d'exercices" ("Exercise base") already exists with the old columns, use `--nom "Banque d'exercices (avec crédits)"` to keep the original base available. The page prefers the base with credits when both exist. A second load of the same snapshot creates no duplicates.

The `scripts/e2e/apps.mjs` smoke test loads a small test catalogue, then checks the migration of 20 rows, search, filters and credits. To replay with the public datasets, set `ROBUSTUS_CATALOGUE_SNAPSHOTS` to a folder with `wger.json` and `free-exercise-db.json`. `SHOTS` keeps the 390 × 844 captures.
