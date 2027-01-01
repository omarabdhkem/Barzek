
## Rules that hold across the fleet

- **Every change to `main` goes branch, pull request, green checks, merge through the pull request.** No direct pushes, even in the repositories where the platform would allow one. The rule is the same in Barzek, barzek-blood, Maabar and OneOS, so that no agent has to remember which repository enforces it.
- **A file that exists in more than one repository is only exercised by the history of the repository it sits in.** A deletion that is invisible in one copy can be fatal in another: the `agent@instinct.com` allowlist in `scripts/check-commit-identity.py` is invisible in barzek-blood, which has none of those commits, and load-bearing in Maabar, which has 261 of its last 300. Change a shared file in every copy in the same shape, and read the parity back per repository with a hash list rather than asserting it.
- **A loop over pages must stop at a wall.** A sign-in or a sudo confirmation is not an answer. A loop that reported twenty "Confirm access" pages as "no permission found" was wrong twenty times in the same way. Recognise the wall, stop, and say the question is unanswered.
