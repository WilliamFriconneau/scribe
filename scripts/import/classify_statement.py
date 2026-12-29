#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Prepare the import of a bank statement into the Finances page.

Reads an .xlsx export (sheets "Date, Valeur, Libellé, Débit, Crédit") or a CSV "Date;Libellé;Montant",
skips internal transfers (savings, between accounts: they are not expenses), classifies the rest by
category with category-rules.json (plus optional personal rules outside the repository) and writes one
CSV "Date;Libellé;Montant" per category, ready for the page import (one category per pass).

  classify_statement.py statement.xlsx output/ [--sheets text,text] [--personal-rules personal.json]
"""
import argparse, collections, csv, datetime, json, os, re, sys, zipfile
import xml.etree.ElementTree as ET

NS = {"m": "http://schemas.openxmlformats.org/spreadsheetml/2006/main", "r": "http://schemas.openxmlformats.org/officeDocument/2006/relationships"}
Q = "{%s}" % NS["m"]


def _col(ref):
    n = 0
    for c in re.match(r"[A-Z]+", ref).group():
        n = n * 26 + ord(c) - 64
    return n - 1


def read_xlsx(path, sheets=None):
    """Return [(sheet name, rows)]; a row = list of texts."""
    z = zipfile.ZipFile(path)
    ss = [("".join(t.text or "" for t in si.iter(Q + "t"))) for si in ET.fromstring(z.read("xl/sharedStrings.xml")).findall("m:si", NS)] if "xl/sharedStrings.xml" in z.namelist() else []
    rels = {r.get("Id"): r.get("Target") for r in ET.fromstring(z.read("xl/_rels/workbook.xml.rels"))}
    out = []
    for s in ET.fromstring(z.read("xl/workbook.xml")).find("m:sheets", NS):
        name = s.get("name")
        if sheets and not any(f in name for f in sheets):
            continue
        target = rels[s.get("{%s}id" % NS["r"])].lstrip("/")
        target = target if target.startswith("xl/") else "xl/" + target
        rows = []
        for r in ET.fromstring(z.read(target)).iter(Q + "row"):
            d = {}
            for c in r.findall("m:c", NS):
                v = c.find("m:v", NS)
                t = c.get("t")
                if t == "inlineStr":
                    d[_col(c.get("r"))] = "".join(x.text or "" for x in c.iter(Q + "t"))
                elif v is not None:
                    d[_col(c.get("r"))] = ss[int(v.text)] if t == "s" else v.text
            if d:
                rows.append([d.get(i, "") for i in range(max(d) + 1)])
        out.append((name, rows))
    return out


def xlsx_transactions(path, sheets=None):
    base = datetime.date(1899, 12, 30)
    res = []
    for name, rows in read_xlsx(path, sheets):
        header = next((i for i, x in enumerate(rows) if x[:3] == ["Date", "Valeur", "Libellé"]), None)
        if header is None:
            continue
        for x in rows[header + 1:]:
            if not x or not re.fullmatch(r"\d+(\.\d+)?", x[0] or ""):
                continue
            x = x + [""] * (5 - len(x))
            amount = (float(x[3]) if x[3] else 0.0) + (float(x[4]) if x[4] else 0.0)
            res.append({"date": (base + datetime.timedelta(int(float(x[0])))).isoformat(), "libelle": x[2].strip(), "montant": round(amount, 2)})
    return res


def csv_transactions(path):
    with open(path, encoding="utf-8-sig", newline="") as f:
        rows = list(csv.reader(f, delimiter=";"))
    return [{"date": r[0], "libelle": r[1].strip(), "montant": round(float(r[2].replace(",", ".")), 2)} for r in rows[1:] if len(r) >= 3 and r[2]]


def load_rules(personal=None):
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "category-rules.json"), encoding="utf-8") as f:
        r = json.load(f)
    internal = list(r["interne"])
    cats = [[n, list(p)] for n, p in r["categories"]]
    if personal:
        with open(personal, encoding="utf-8") as f:
            p = json.load(f)
        internal = p.get("interne", []) + internal
        for name, patterns in p.get("categories", []):
            for c in cats:
                if c[0] == name:
                    c[1] = patterns + c[1]
                    break
            else:
                cats.append([name, list(patterns)])
    return {"interne": [re.compile(m, re.I) for m in internal], "categories": [(n, [re.compile(m, re.I) for m in p]) for n, p in cats], "defaut": r.get("defaut", "Divers")}


def classify(label, rules):
    """Return "INTERNAL" or the category name."""
    if any(rx.search(label) for rx in rules["interne"]):
        return "INTERNAL"
    for name, patterns in rules["categories"]:
        if any(rx.search(label) for rx in patterns):
            return name
    return rules["defaut"]


def write_output(transactions, rules, folder):
    os.makedirs(folder, mode=0o700, exist_ok=True)
    by_category = collections.defaultdict(list)
    for m in transactions:
        by_category[classify(m["libelle"], rules)].append(m)
    summary = {}
    for category, rows in by_category.items():
        summary[category] = len(rows)
        if category == "INTERNAL":
            continue
        rows.sort(key=lambda m: m["date"])
        with open(os.path.join(folder, category + ".csv"), "w", encoding="utf-8", newline="") as f:
            w = csv.writer(f, delimiter=";")
            w.writerow(["Date", "Libellé", "Montant"])
            for m in rows:
                w.writerow([m["date"], m["libelle"], "%.2f" % m["montant"]])
    return summary


if __name__ == "__main__":
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("input")
    a.add_argument("output")
    a.add_argument("--sheets", help="comma-separated pieces of sheet names to keep")
    a.add_argument("--personal-rules")
    o = a.parse_args()
    mv = csv_transactions(o.input) if o.input.lower().endswith(".csv") else xlsx_transactions(o.input, o.sheets.split(",") if o.sheets else None)
    r = write_output(mv, load_rules(o.personal_rules), o.output)
    print(json.dumps({"read": len(mv), "to_import": sum(v for k, v in r.items() if k != "INTERNAL"), "internal_excluded": r.get("INTERNAL", 0), "by_category": {k: v for k, v in r.items() if k != "INTERNAL"}}, ensure_ascii=False))
