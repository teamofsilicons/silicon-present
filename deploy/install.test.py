"""The web service must keep browser sessions on disk, outside the release, or every restart can end sign-ins."""
from pathlib import Path
import re
import unittest

installer = Path(__file__).with_name("install.py").read_text()


class WebUnit(unittest.TestCase):
    def test_web_service_has_durable_private_session_storage(self):
        entry = re.search(r"\('web', 'present-web', '[^']*', '([^']*)'\)", installer)
        self.assertIsNotNone(entry, "the installer still defines the web service")
        settings = entry.group(1).split("\\n")
        path = next((s.split("=", 2)[2] for s in settings if s.startswith("Environment=REFRESH_STATE_PATH=")), "")
        self.assertTrue(path.startswith("/var/lib/present-browser-sessions/"), "session state is configured, outside the release")
        self.assertIn("StateDirectory=present-browser-sessions", settings)
        self.assertIn("StateDirectoryMode=0700", settings)
        self.assertIn("ReadWritePaths=/var/lib/present-browser-sessions", settings)


if __name__ == "__main__":
    unittest.main()
