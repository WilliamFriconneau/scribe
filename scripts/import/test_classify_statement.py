# SPDX-License-Identifier: AGPL-3.0-only
import json, os, tempfile, unittest
import classify_statement as c

R = c.load_rules()


class Classification(unittest.TestCase):
    def test_categories(self):
        for lib, cat in [("CARTE LIDL VILLE-EXEMPLE 03/05", "Alimentation"), ("PRLV SEPA FOURNISSEUR EDF CLIENT", "Logement"),
                         ("PH VILLE-EXEMPLE 02/05 CARTE", "Soins"), ("PRLV SEPA OPERATEUR ORANGE", "Abonnements"),
                         ("PRLV SEPA AMAZON PAYMENTS", "Loisirs"), ("CARTE AU MOULIN 04/05", "Divers"), ("CARTE TOTALEMENT BIO", "Divers"), ("CARTE ORANGERIE DU PARC", "Divers"), ("PRLV FREEBOX", "Abonnements"), ("CARTE OPTIQUE", "Soins"), ("PEAGE AUTOROUTE 04/05", "Transport")]:
            self.assertEqual(c.classify(lib, R), cat, lib)

    def test_internal_transfers_excluded(self):
        for lib in ["VIR LIVRET EXEMPLE VERS COURANT", "VIR EPARGNE ENFANT", "PLAN ASSUR VIE X1", "DEBLOCAGE PRET 12", "DECOUVERT"]:
            self.assertEqual(c.classify(lib, R), "INTERNAL", lib)

    def test_personal_rules_take_precedence(self):
        with tempfile.TemporaryDirectory() as d:
            p = os.path.join(d, "personal.json")
            json.dump({"interne": ["^VIR DE MME EXEMPLE"], "categories": [["Alimentation", ["BOUCHERIE DU COIN"]]]}, open(p, "w"))
            r = c.load_rules(p)
            self.assertEqual(c.classify("VIR DE MME EXEMPLE", r), "INTERNAL")
            self.assertEqual(c.classify("BOUCHERIE DU COIN 01/02", r), "Alimentation")
            self.assertEqual(c.classify("BOUCHERIE DU COIN 01/02", R), "Divers")

    def test_writes_one_csv_per_category(self):
        mv = [{"date": "2026-01-02", "libelle": "CARTE LIDL X", "montant": -12.5}, {"date": "2026-01-03", "libelle": "VIR LIVRET EXEMPLE", "montant": -50.0},
              {"date": "2026-01-04", "libelle": "VIR PAIE EXEMPLE", "montant": 2000.0}]
        with tempfile.TemporaryDirectory() as d:
            res = c.write_output(mv, R, d)
            self.assertEqual(res, {"Alimentation": 1, "INTERNAL": 1, "Divers": 1})
            self.assertEqual(sorted(os.listdir(d)), ["Alimentation.csv", "Divers.csv"])
            self.assertIn("2026-01-02;CARTE LIDL X;-12.50", open(os.path.join(d, "Alimentation.csv"), encoding="utf-8").read())


if __name__ == "__main__":
    unittest.main()
