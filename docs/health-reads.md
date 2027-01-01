# Health key: reading noted entries

`health_moods`, `health_measures`, `health_workouts` and `health_food` are offered to a health key that has full
rights on the space, like `health_symptoms`. Arguments: `space` (optional with one space), `since`
(`YYYY-MM-DD`), `limit` (1 to 200, 50 by default). Reply: `{space, total, items}`, newest first.

Entries whose `source` starts with `apple`, `kalios` or `open-wearables` are never returned.
`id` does not change when an entry is corrected; `modified` (Unix seconds) grows. A removed entry
stops being listed. Times are local wall-clock `HH:MM`: no UTC offset is stored.

| Tool | Base | Item fields |
|---|---|---|
| `health_moods` | `Humeur (état d'esprit)` | `id`, `modified`, `date`, `heure`, `type`, `valence` (1 to 7), `valence_apple` (-1 to 1, as text), `emotions_apple`, `associations_apple`, `source` |
| `health_measures` | `Santé quotidienne` | `id`, `modified`, `date`, `source`, `values` (the numeric columns) |
| `health_workouts` | `Activités` and `Carnet d'entraînement v2` | `id`, `modified`, `date`, `heure_debut`, `heure_fin`, `type`, `duree_min`, `distance_km`, `kcal`, `fc_moy`, `fc_max`, `source`, `series` |
| `health_food` | `Registre alimentaire` | `id`, `modified`, `date`, `heure`, `libelle`, `kcal`, `proteines_g`, `glucides_g`, `lipides_g`, any other noted nutrient column, `source` |

A food entry holds the totals of one day: when more is noted that day, `modified` grows and the client
replaces what it wrote. `libelle` is the description kept with the day.

A training log session groups the sets marked done by date, session and type; `series` counts them.
Its times and numbers are empty or null when nobody noted them: a client does not invent them, and
checks that the health app does not already hold the same workout.
