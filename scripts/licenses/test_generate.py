import tempfile
import unittest
from pathlib import Path

import generate
from supplements import DIRECTORY


class NoticeTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def package(self, name="example", version="1.0.0", license="MIT"):
        return {
            "id": f"{name}@{version}",
            "name": name,
            "version": version,
            "manifest_path": str(self.root / "Cargo.toml"),
            "source": generate.REGISTRY,
            "license": license,
        }

    def test_tree_controls_versions_and_excludes_workspace_and_dev_dependencies(self):
        app = self.package("hanji")
        first, second = self.package(), self.package(version="2.0.0")
        metadata = {
            "workspace_members": [app["id"]],
            "packages": [app, first, second, self.package("dev-only")],
        }
        tree = ("hanji v1.0.0 (/path with spaces)\nexample v2.0.0 (proc-macro)\n"
                "example v1.0.0\nexample v1.0.0 (*)\n")
        self.assertEqual(generate.select_packages(tree, metadata), [first, second])

    def test_unknown_missing_and_ambiguous_sources_fail(self):
        package = self.package()
        for packages in [[], [package, package], [dict(package, source=None)]]:
            with self.subTest(packages=packages), self.assertRaises(ValueError):
                generate.select_packages("example v1.0.0", {
                    "packages": packages, "workspace_members": [],
                })

    def test_includes_nested_notices_and_deduplicates_identical_text(self):
        mit = (DIRECTORY / "MIT.txt").read_text(encoding="utf-8")
        (self.root / "LICENSE").write_text("Copyright Example\n" + mit, encoding="utf-8")
        nested = self.root / "src"
        nested.mkdir()
        (nested / "NOTICE.txt").write_text("Nested attribution", encoding="utf-8")
        (nested / "copying.rs").write_text("unrelated source", encoding="utf-8")
        result = generate.render([self.package(), self.package("other")])
        self.assertEqual(result.count("Copyright Example"), 1)
        self.assertEqual(result.count("[1] LICENSE"), 2)
        self.assertIn("Nested attribution", result)
        self.assertNotIn("unrelated source", result)
        self.assertNotIn(str(self.root), result)

    def test_missing_empty_and_label_only_licenses_fail(self):
        for text in (None, "", "MIT", "https://opensource.org/license/mit"):
            if text is not None:
                (self.root / "LICENSE").write_text(text, encoding="utf-8")
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, "example-1.0.0"):
                generate.render([self.package()])

    def test_nested_license_does_not_replace_the_packages_own_terms(self):
        nested = self.root / "vendor"
        nested.mkdir()
        (nested / "LICENSE").write_bytes((DIRECTORY / "MIT.txt").read_bytes())
        with self.assertRaisesRegex(ValueError, "example-1.0.0"):
            generate.render([self.package()])

    def test_apache_alternative_preserves_attribution(self):
        terms = (DIRECTORY / "Apache-2.0.txt").read_text(encoding="utf-8")
        (self.root / "LICENSE-APACHE").write_text("Copyright Example\n" + terms, encoding="utf-8")
        (self.root / "LICENSE-GPLv2").write_text("Alternate license", encoding="utf-8")
        package = self.package("self_cell", "1.2.2", "Apache-2.0 OR GPL-2.0-only")
        result = generate.render([package])
        self.assertIn("self_cell 1.2.2 — Apache-2.0", result)
        self.assertIn("Copyright Example", result)
        self.assertNotIn("Alternate license", result)

    def test_supplement_only_applies_to_reviewed_version(self):
        result = generate.render([self.package("blade-graphics", "0.7.1")])
        self.assertIn("Copyright (c) 2022 Dzmitry Malyshau", result)
        self.assertIn("Permission is hereby granted", result)
        with self.assertRaisesRegex(ValueError, "blade-graphics-0.7.2"):
            generate.render([self.package("blade-graphics", "0.7.2")])

    def test_compound_license_requires_both_parts(self):
        (self.root / "LICENSE").write_bytes((DIRECTORY / "Apache-2.0.txt").read_bytes())
        with self.assertRaisesRegex(ValueError, "ISC"):
            generate.render([self.package(license="Apache-2.0 AND ISC")])
        with self.assertRaisesRegex(ValueError, "unreviewed"):
            generate.render([self.package(license="GPL-2.0-only")])

    def test_mpl_source_link_is_versioned_and_new_mpl_packages_require_review(self):
        (self.root / "LICENSE.txt").write_text(
            "Mozilla Public License Version 2.0\n3.2. Distribution of Executable Form\nExhibit B",
            encoding="utf-8",
        )
        package = self.package("option-ext", "0.2.0", "MPL-2.0")
        result = generate.render([package])
        self.assertIn("https://static.crates.io/crates/option-ext/option-ext-0.2.0.crate", result)
        self.assertIn("unmodified source under MPL-2.0", result)
        with self.assertRaisesRegex(ValueError, "review license"):
            generate.render([self.package(license="MPL-2.0")])
