<!-- Title: Conventional Commit, e.g. "fix(cli): keep exit code 11 when no files match". It becomes the squash commit. -->
<!-- Base: develop. Only release/* and hotfix/* target main. -->

## What and why

Closes #

## Checklist
- [ ] Base branch is `develop` (or `main` for release/* and hotfix/*)
- [ ] Commits and title follow Conventional Commits
- [ ] Every commit is signed off (`git commit -s`)
- [ ] Behavior changes have a case in tests/cases
- [ ] Intentional differences are listed in DIFFERENCES.md
- [ ] No Info-ZIP code, tables or manual text copied
