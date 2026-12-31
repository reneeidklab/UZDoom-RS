import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from rnscript import compile_source, compile_zscript


class RNScriptTests(unittest.TestCase):
    def test_example(self):
        source = (Path(__file__).resolve().parents[2] / "docs/rnplugs/FnafPlayer.rn").read_text(encoding="utf-8")
        result = compile_source(source)
        self.assertIn("class FnafPlayer : DoomPlayer", result)
        self.assertIn("rnplug0.SprintButton = BT_USER1;", result)
        self.assertIn("rnplug1.EnableVault = true;", result)
        self.assertLess(result.index("RNAddPlugin(rnplug0)"), result.index("RNAddPlugin(rnplug1)"))

    def test_empty_and_custom_plugins(self):
        result = compile_source('class A : DoomPlayer { Plugins {} } '
                                'class B : A { Plugins { Custom { Amount = -2.5; } } }')
        self.assertIn("class A : DoomPlayer", result)
        self.assertIn('Custom(new("Custom"))', result)
        self.assertIn("rnplug0.Amount = -2.5;", result)

    def test_rejects_invalid_syntax(self):
        for source in [
            "class A : B { Plugins { X { V = 1; V = 2; } } }",
            "class A : B { Plugins { X { V = 1 } } }",
            "class A : B { Plugins {} } class A : B { Plugins {} }",
            "class A : B { Plugins { X { V = 1; } }",
            "class A : B { Plugins { X { V = @; } } }",
        ]:
            with self.subTest(source=source), self.assertRaises(ValueError):
                compile_source(source)

    def test_zscript_expansion_preserves_other_code(self):
        source = '''version "5.0"
class A : DoomPlayer {
    // Plugins { ignored }
    Plugins { RNSourceMovement { SprintScale = 1.4; } }
    void Example() { Console.Printf("Plugins { }"); }
}'''
        result = compile_zscript(source)
        self.assertIn('version "5.0"', result)
        self.assertIn("override void RNConfigurePlugins()", result)
        self.assertIn("rnplug0.SprintScale = 1.4;", result)
        self.assertIn('Console.Printf("Plugins { }")', result)
        self.assertIn("// Plugins { ignored }", result)


if __name__ == "__main__":
    unittest.main()
