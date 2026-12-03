"""A locale change must keep users' correspondence with the documented operator."""
import re


def test_ptbr_preserves_operator_mailboxes(repo_root):
    for module in ("legal", "feedback"):
        upstream = (repo_root / f"packages/lj-web/src/i18n/fr/{module}.rs").read_text()
        localized = (repo_root / f"overlay/locales/pt-BR/{module}.json").read_text()
        mailbox = r"contact[a-z]*@[\w.-]+\.[a-z]{2,}"
        assert set(re.findall(mailbox, localized)) == set(re.findall(mailbox, upstream))
