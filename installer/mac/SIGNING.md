# Signing the Mac app

## Only to try it out

`scripts/mac/package.sh` signs the app without a certificate if there is no `SIGN_IDENTITY`. That is enough to run it, but not for macOS to trust it:

- Whoever downloads it sees that Apple can't check it. They have to try to open it once and then choose **Open Anyway** in **System Settings → Privacy & Security**.
- For macOS every build is another app. After each new version it asks again for the Keychain, and **Accessibility** and **Screen & System Audio Recording** have to be switched off and on again.

## For everybody

This needs a membership in the Apple Developer Program, which costs money every year, and a `Developer ID Application` certificate from it in the Keychain of the Mac that builds.

```bash
# Once. It asks for the password and keeps it in the Keychain.
xcrun notarytool store-credentials tandem --apple-id YOU@EXAMPLE.COM --team-id TEAMID

SIGN_IDENTITY="Developer ID Application: NAME (TEAMID)" bash scripts/mac/package.sh
xcrun notarytool submit target/mac-package/*.dmg --keychain-profile tandem --wait
xcrun stapler staple target/mac-package/*.dmg
spctl --assess --type open --context context:primary-signature --verbose target/mac-package/*.dmg
```

`notarytool` sends the app to Apple. Nothing in this repository does that by itself, and the workflow in `.github/workflows` has no certificate.

Then the app stays the same one for macOS after an update, so what was allowed stays allowed.
