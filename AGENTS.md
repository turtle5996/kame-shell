# Notes for AI agents

## Signing the macOS app locally

- Sign only with `scripts/sign-macos.sh path/to/kame-shell.app`. Do not write your own signing script.
- Never run `security list-keychains -s`, `security default-keychain -s` or `security login-keychain -s` on this
  machine, and do not copy the signing step from `.github/workflows/release.yml`: it is only for throwaway CI runners.
  Changing the search list has repeatedly broken the logins of other apps (agy: "exit status 45").
- If the list is already broken, this restores it:
  `security list-keychains -d user -s ~/Library/Keychains/login.keychain-db`

## Releasing

- Push the `v*` tag, then run `scripts/release-macos.sh <tag>` on the MacBook (Turtleui-MacBookAir). CI builds only the
  Linux and Windows files, and publishes the release once the macOS files are uploaded.
