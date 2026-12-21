# Reporting a security concern

Kithrail is a preview for private teams. Keep daemon profiles, recovery material, device credentials, account data and private project inputs off public issue trackers. Run development and validation only in the supported isolated guests. Read the [security model](docs/security.md) before enrolling a machine or a hosted provider.

[Report a vulnerability privately on GitHub](https://github.com/KithrailLabs/kithrail/security/advisories/new). Sign in and include the affected version, host architecture and a minimal reproduction with synthetic data. If the form is unavailable, contact the repository maintainers privately before sending details. Avoid sending active keys, live invitations, raw logs, private patches or unredacted screenshots. Revoke a credential at the issuing service if you suspect it was exposed.

## Before sharing source

- Check the exact Git tree and its reachable history. Use a [GitHub no-reply address](https://docs.github.com/en/account-and-profile/reference/email-addresses-reference) if you prefer to keep your personal address private. Check both the author and committer.
- Keep checkout previews, local model folders, private tool images, dependency registries, exported work, backups and screenshots outside the repository. The built-in templates have no real project commits.
- Review your staged changes before committing. The preflight below inspects committed content in a full clone. It checks every reachable version of a file as well as refs, author addresses, commit messages and annotated tags. It expects GitHub no-reply addresses.
- Repository secret scanning and push protection cover recognized credential patterns. If GitHub blocks a push, remove any sensitive data from every affected commit and rotate any exposed credential. Recheck the outgoing history before trying again.
- If sensitive data entered Git, [review GitHub’s removal guidance](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/removing-sensitive-data-from-a-repository) before changing visibility. A force-push alone can leave old commits accessible.
- Review release files independently. Source checks cannot clear a binary, a third-party license or a project-specific worker image for redistribution. A task approval never authorizes a release or a change to the running application.

## Check a Kithrail checkout before pushing

Install [Gitleaks](https://github.com/gitleaks/gitleaks) with support for the `git` and `stdin` commands. Save the full ID of the first public commit from a trusted copy of [KithrailLabs/kithrail](https://github.com/KithrailLabs/kithrail) outside your working tree. Set `KITHRAIL_ROOT` to that pinned ID before checking a checkout. From the repository root, run

```sh
: "${KITHRAIL_ROOT:?Set KITHRAIL_ROOT to the trusted root commit ID}"
python3 -B scripts/verify_public_source.py . --expected-root "$KITHRAIL_ROOT"
```

This check covers all local branches, remote-tracking branches and tags. If your checkout has unrelated history, start with a fresh public clone and transfer only the changes you reviewed. Avoid merging unrelated histories or pushing a mirror.

To check for private project names, paths or revision IDs, add `--private-terms "$PATH_OUTSIDE_THE_REPO"` with one literal per line. Keep the file outside the checkout. The command reports counts or a reason for stopping. It does not print matches, contact the remote, change visibility or push code. Review the outgoing diff and artwork separately. Automated checks can miss sensitive data.
