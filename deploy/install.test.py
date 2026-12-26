"""The server runs the backend only: pages are on Vercel, and nothing an earlier release stored is removed."""
from pathlib import Path
import re
import unittest

here = Path(__file__).parent
installer = (here / "install.py").read_text()


class BackendOnly(unittest.TestCase):
    def test_only_the_backend_address_is_served(self):
        caddy = re.search(r"'/etc/present-caddy/Caddyfile', '''(.*?)'''", installer, re.S).group(1)
        self.assertEqual(re.findall(r"^\s*(\S+\.com) \{", caddy, re.M), ["backend.present.teamofsilicons.com"])
        self.assertNotIn("4320", installer)
        self.assertNotIn("web/", (here / "package.py").read_text())

    def test_an_earlier_website_is_stopped_last_and_comes_back_if_the_install_fails(self):
        self.assertRegex(installer, r"services = \[[^]]*'present-web'")
        stop = installer.index("'disable', '--now', 'present-web'")
        self.assertGreater(stop, installer.index("healthy('http://127.0.0.1:4322/health')"))
        self.assertGreater(stop, installer.index("run('systemctl', 'restart', 'present-caddy')"))

    def test_browser_sessions_are_never_removed(self):
        self.assertNotIn("present-browser-sessions", installer)
        self.assertNotIn("SESSION_SECRET", installer)


if __name__ == "__main__":
    unittest.main()
