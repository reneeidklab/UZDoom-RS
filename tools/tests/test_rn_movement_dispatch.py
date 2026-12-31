import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


class MovementDispatchTests(unittest.TestCase):
    def test_native_movement_is_in_fallback_branch(self):
        source = (ROOT / "wadsrc/static/zscript/actors/player/player.zs").read_text(encoding="utf-8")
        handle = source.split("virtual void HandleMovement()", 1)[1].split("virtual void CheckUndoMorph()", 1)[0]
        driver, native = handle.split("else\n\t\t\t{\n\t\t\t\tMovePlayer();", 1)
        self.assertIn("if (RNDriveMovement())", driver)
        self.assertIn("CheckJump();", native)
        self.assertIn("CheckMoveUpDown();", native)
        self.assertIn("movementDriver.DriveCrouch(self, totallyfrozen);", source)

    def test_addons_do_not_call_native_movement(self):
        source = (ROOT / "wadsrc/static/zscript/rnplugs.zs").read_text(encoding="utf-8")
        for method in ("RNMovePlayer(", "RNCheckJump(", "RNCheckMoveUpDown("):
            self.assertNotIn(method, source)

    def test_controller_does_not_use_pawn_speed(self):
        source = (ROOT / "wadsrc/static/zscript/rnplugs.zs").read_text(encoding="utf-8")
        for expression in ("pawn.Speed", "pawn.JumpZ", "pawn.TweakSpeeds("):
            self.assertNotIn(expression, source)
        self.assertIn("GroundSpeed) * scale", source)


if __name__ == "__main__":
    unittest.main()
