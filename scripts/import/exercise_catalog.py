#!/usr/bin/env python3
"""Prepare the Scribe exercise bank from local JSON snapshots, without writing to Scribe."""
# SPDX-License-Identifier: AGPL-3.0-only

import argparse
from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path
import re
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener
import unicodedata

BANK_NAME = "Banque d'exercices"
TEXT_COLUMNS = (
    "groupe", "groupe_secondaire", "materiel", "type", "variantes", "description",
    "categorie", "niveau", "mecanique", "force", "source", "licence", "auteur", "reference",
    "url_source", "url_licence",
)
REQUIRED_LEGACY_COLUMNS = {
    "exercice": "text", "actif": "bool", "repos_s": "integer",
}
LICENSES = {
    1: ("CC-BY-SA 3.0", "https://creativecommons.org/licenses/by-sa/3.0/"),
    2: ("CC-BY-SA 4.0", "https://creativecommons.org/licenses/by-sa/4.0/"),
    3: ("CC0 1.0", "https://creativecommons.org/publicdomain/zero/1.0/"),
    4: ("CC-BY 4.0", "https://creativecommons.org/licenses/by/4.0/"),
}
MUSCLES = {
    "abs": "Abdominaux", "abdominals": "Abdominaux", "abductors": "Abducteurs",
    "adductors": "Adducteurs", "biceps": "Biceps", "brachialis": "Brachial",
    "calves": "Mollets", "chest": "Pectoraux", "forearms": "Avant-bras",
    "glutes": "Fessiers", "hamstrings": "Ischio-jambiers", "lats": "Dorsaux",
    "lower back": "Lombaires", "middle back": "Milieu du dos", "neck": "Cou",
    "obliquus externus abdominis": "Obliques", "quads": "Quadriceps",
    "quadriceps": "Quadriceps", "serratus anterior": "Dentelé antérieur",
    "shoulders": "Épaules", "soleus": "Soléaire", "trapezius": "Trapèzes",
    "traps": "Trapèzes", "triceps": "Triceps",
}
EQUIPMENT = {
    "bands": "Élastique", "barbell": "Barre", "bench": "Banc",
    "body only": "Poids du corps", "cable": "Poulie", "cable machine": "Poulie",
    "dumbbell": "Haltères", "e-z curl bar": "Barre EZ", "exercise ball": "Ballon",
    "foam roll": "Rouleau", "gym mat": "Tapis", "incline bench": "Banc incliné",
    "kettlebell": "Kettlebell", "kettlebells": "Kettlebell", "machine": "Machine",
    "medicine ball": "Medecine-ball", "none (bodyweight exercise)": "Poids du corps",
    "other": "Autre", "pull-up bar": "Barre de traction", "resistance band": "Élastique",
    "swiss ball": "Ballon", "sz-bar": "Barre EZ",
}


def name_key(text):
    """Accent, punctuation and case differences do not change a name."""
    ascii_like = "".join(
        char for char in unicodedata.normalize("NFKD", text.casefold())
        if not unicodedata.combining(char)
    )
    return " ".join(re.findall(r"[^\W_]+", ascii_like))


def labels(names, translations):
    return " / ".join(dict.fromkeys(translations.get(name.casefold(), name) for name in names if name))


def wger_entries(snapshot, report):
    records = snapshot.get("results") if isinstance(snapshot, dict) else snapshot
    if not isinstance(records, list) or not records:
        raise ValueError("wger snapshot is empty or invalid")
    if isinstance(snapshot, dict) and (snapshot.get("next") or snapshot.get("count", len(records)) != len(records)):
        raise ValueError("wger snapshot is incomplete: collect all pages before the import")
    for record in records:
        base_license = record.get("license")
        if isinstance(base_license, dict):
            base_license = base_license.get("id")
        author = (record.get("license_author") or "").strip()
        if base_license not in LICENSES or not author:
            report["wger_without_base_credit"] += 1
            continue
        translations = [
            t for t in record.get("translations", [])
            if t.get("name", "").strip() and t.get("license") in LICENSES
            and (t.get("license_author") or "").strip()
        ]
        translation = next((t for t in translations if t.get("language") == 12), None)
        if translation is None:
            translation = next((t for t in translations if t.get("language") == 2), None)
        if translation is None:
            report["wger_without_credited_text"] += 1
            continue
        if translation["language"] == 2:
            report["wger_english_text"] += 1
        licence, licence_url = LICENSES[translation["license"]]
        base_name, base_url = LICENSES[base_license]
        translation_author = translation["license_author"].strip()
        if (base_license, author) == (translation["license"], translation_author):
            credit = author
        else:
            credit = f"Fiche : {author} ({base_name}) · Texte : {translation_author} ({licence})"
            licence = " / ".join(dict.fromkeys((base_name, licence)))
            licence_url = " / ".join(dict.fromkeys((base_url, licence_url)))
        number = record["id"]
        group = labels((m.get("name_en") or m["name"] for m in record.get("muscles", [])), MUSCLES)
        equipment = labels((e["name"] for e in record.get("equipment", [])), EQUIPMENT)
        names = {name_key(t["name"]) for t in translations}
        yield ({
            "exercice": translation["name"].strip(), "groupe": group,
            "groupe_secondaire": labels((m.get("name_en") or m["name"] for m in record.get("muscles_secondary", [])), MUSCLES),
            "materiel": equipment, "type": "Cardio" if record.get("category", {}).get("name") == "Cardio" else "Musculation",
            "categorie": record.get("category", {}).get("name"),
            "description": (translation.get("description_source") or "").strip(),
            "source": "wger", "licence": licence, "auteur": credit, "reference": f"wger:{number}",
            "url_source": f"https://wger.de/api/v2/exerciseinfo/{number}/", "url_licence": licence_url,
            "actif": True,
        }, names, record.get("variation_group"))


def free_entries(records):
    if not isinstance(records, list) or not records:
        raise ValueError("free-exercise-db snapshot is empty or invalid")
    for record in records:
        name = record["name"].strip()
        number = record["id"]
        yield ({
            "exercice": name, "groupe": labels(record.get("primaryMuscles", []), MUSCLES),
            "groupe_secondaire": labels(record.get("secondaryMuscles", []), MUSCLES),
            "materiel": labels([record.get("equipment")], EQUIPMENT),
            "type": "Cardio" if record.get("category") == "cardio" else "Musculation",
            "description": "\n".join(record.get("instructions", [])),
            "categorie": record.get("category"), "niveau": record.get("level"), "mecanique": record.get("mechanic"),
            "force": record.get("force"), "source": "free-exercise-db", "licence": "Unlicense",
            "auteur": "Contributeurs de free-exercise-db", "reference": f"free-exercise-db:{number}",
            "url_source": "https://github.com/yuhonas/free-exercise-db",
            "url_licence": "https://unlicense.org/", "actif": True,
        }, {name_key(name)}, None)


def prepare(legacy, wger, free):
    report = Counter()
    groups = defaultdict(list)
    candidates = []
    used_names = set()
    for row, names, variation in wger_entries(wger, report):
        key = name_key(row["exercice"])
        if key in used_names:
            report["wger_duplicates"] += 1
            continue
        used_names.add(key)
        candidates.append((row, names))
        if variation is not None:
            groups[variation].append(row)
    report["wger"] = len(candidates)
    for group in groups.values():
        for row in group:
            row["variantes"] = " / ".join(other["exercice"] for other in group if other is not row)
    wger_aliases = set().union(*(names for _, names in candidates))
    for row, names, _ in free_entries(free):
        key = name_key(row["exercice"])
        if not key or key in used_names or key in wger_aliases:
            report["free_duplicates"] += 1
            continue
        used_names.add(key)
        candidates.append((row, names))
        report["free_exercise_db"] += 1

    existing = [dict(row["values"]) for row in legacy["rows"]]
    report["existing_rows"] = len(existing)
    existing_keys = Counter(name_key(v["exercice"]) for v in existing)
    by_name = defaultdict(list)
    for row, names in candidates:
        for name in names:
            by_name[name].append(row)
    consumed = set()
    for entry in existing:
        key = name_key(entry["exercice"])
        matches = by_name[key]
        if len(matches) != 1 or existing_keys[key] != 1 or entry.get("source"):
            report["needs_review"] += 1
            continue
        chosen = matches[0]
        if chosen["reference"] in consumed:
            report["needs_review"] += 1
            continue
        consumed.add(chosen["reference"])
        for column, value in chosen.items():
            if column not in ("exercice", "description", "actif") and value and not entry.get(column):
                entry[column] = value
        report["matches"] += 1
    additions = [
        {k: v for k, v in row.items() if v is not None and v != ""}
        for row, _ in candidates
        if row["reference"] not in consumed and name_key(row["exercice"]) not in existing_keys
    ]
    report["added"] = len(additions)
    columns = {column["name"]: column for column in legacy["columns"]}
    for name, kind in {**REQUIRED_LEGACY_COLUMNS, **dict.fromkeys(TEXT_COLUMNS, "text")}.items():
        columns.setdefault(name, {"name": name, "kind": kind, "required": name == "exercice"})
    required = {name for name, column in columns.items() if column.get("required")}
    for row in [*existing, *additions]:
        missing = [name for name in sorted(required) if row.get(name) in (None, "")]
        if missing:
            raise ValueError(f"Required columns to fill before loading: {', '.join(missing)}")
    rows = []
    for index, (old, values) in enumerate(zip(legacy["rows"], existing)):
        identity = old.get("id") or hashlib.sha256(
            json.dumps([index, old["values"]], sort_keys=True).encode()
        ).hexdigest()
        row = {"values": values, "origin": ["bank-migration", identity]}
        if "created_at" in old:
            row["at"] = old["created_at"]
        rows.append(row)
    rows.extend({"values": row, "origin": ["exercise-catalog", row["reference"]]} for row in additions)
    return {"name": BANK_NAME, "columns": list(columns.values()), "rows": rows, "report": report}


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def load_bank(prepared, endpoint, key, space):
    """Create or resume the staged bank. Stable origins make batch retries safe."""
    target = urlsplit(endpoint)
    if target.scheme != "https" and not (target.scheme == "http" and target.hostname in {"localhost", "127.0.0.1", "::1"}):
        raise ValueError("Use HTTPS or a local instance for loading")
    opener = build_opener(NoRedirect())
    def call(name, arguments):
        payload = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": name, "arguments": arguments}}
        request = Request(endpoint, json.dumps(payload).encode(),
                          {"Content-Type": "application/json", "Authorization": "Bearer " + key})
        with opener.open(request, timeout=30) as response:
            reply = json.load(response)
        if "error" in reply:
            raise ValueError(f"{name}: {reply['error']['message']}")
        result = reply["result"]
        content = result["content"][0]["text"]
        if result.get("isError"):
            raise ValueError(f"{name}: {content}")
        return json.loads(content)

    base = next((base for base in call("base_list", {"space": space}) if base["name"] == prepared["name"]), None)
    if base is None:
        base = call("base_create", {"space": space, "name": prepared["name"], "columns": prepared["columns"]})
    else:
        base = call("base_list", {"base": base["id"], "full": True})[0]
        if base["columns"] != prepared["columns"]:
            raise ValueError("A bank with this name exists with different columns; choose a distinct resume name")
    for start in range(0, len(prepared["rows"]), 200):
        batch = prepared["rows"][start:start + 200]
        call("base_add", {"base": base["id"], "rows": batch})
    return base["id"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--legacy", type=Path, required=True, help="Typed JSON export with columns and rows")
    parser.add_argument("--name", choices=[BANK_NAME, BANK_NAME + " (avec crédits)"], default=BANK_NAME)
    parser.add_argument("--load", metavar="URL_MCP", help="Load the prepared bank into the given instance")
    parser.add_argument("--space")
    parser.add_argument("--key-file", type=Path, help="MCP key file for --load")
    parser.add_argument("--wger", type=Path, required=True, help="Full exerciseinfo snapshot")
    parser.add_argument("--free-exercise-db", type=Path, required=True, help="Exercise JSON snapshot")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.load and not (args.space and args.key_file):
        parser.error("--load requires --space and --key-file")

    def read(path):
        return json.loads(path.read_text(encoding="utf-8"))

    result = prepare(read(args.legacy), read(args.wger), read(args.free_exercise_db))
    result["name"] = args.name
    serialized = json.dumps(result, ensure_ascii=False, indent=2) + "\n"
    try:
        with args.output.open("x", encoding="utf-8") as output:
            output.write(serialized)
    except FileExistsError:
        if args.output.read_text(encoding="utf-8") != serialized:
            raise
    if args.load:
        key = args.key_file.read_text(encoding="utf-8").strip()
        print(load_bank(result, args.load, key, args.space))
    print(json.dumps(result["report"], ensure_ascii=False, sort_keys=True))


if __name__ == "__main__":
    main()
