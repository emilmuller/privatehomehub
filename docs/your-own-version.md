# Your own version

You can change Private Home Hub and use your own version at home. Your hub and apps then update from your repository, and you can still take over what is new in the official version.

The license is the [AGPL-3.0](../LICENSE): everyone who uses your version may have its source code. The page **Settings**, **Updates** links to your repository for that.

## Set it up

1. Fork the repository on GitHub, and allow workflows under **Actions**.

   A fork is always public. For a private version, create an empty private repository and push a copy there. Hubs can't download from a private repository, so give them the versions in a folder: `homehub-server install --updates-from <folder>`.
2. Create a release key, and keep the file outside the repository:

   ```
   cargo run --bin homehub-release -- new-key release-key.txt
   ```

   It prints the fingerprint of the key. Store a second copy of the file somewhere safe. Without it, you can't publish updates that your hubs accept.
3. Enter your repository and the fingerprint in [`publisher.toml`](../publisher.toml). For release notes of your own, enter another file under `news`, so that `NEWS.md` stays as it is.

Everything else follows from `publisher.toml`: where hubs look for updates, whose updates they accept, what the install scripts download, and where feature requests go. The workflow **Release** stops if the file still names another repository.

## Publish a version

1. Add `## 1.0.0` with a few lines to your release notes, and push. Your version numbers have nothing to do with the official ones. Each one has to be higher than your last.
2. Run the workflow **Release** with the version. It builds everything into a draft and runs all tests.
3. Sign the draft with `scripts\release.ps1 -Version 1.0.0 -Key <file>`, and publish it with `scripts\release.ps1 -Version 1.0.0 -Publish`.

People install it from the releases of your repository, in the same way as the official version.

## Make changes that merge easily

- **Put a new feature into a crate of its own.** [Adding a feature](architecture.md#adding-a-feature) says how. It then has its own tables, and the only lines in common with the official version are the ones that add it.
- **Name a migration after the time if it belongs to an official feature**, with `fork_` in front, such as `crates/hub-calendar/migrations/20270103120000_fork_garden.sql`. The official version counts from 0001, so the numbers never collide. The migration may add tables, and columns that can be empty or have a default. It must not rename, change or remove anything, because the official version still uses it.
- **Never edit a migration that a hub has had.** Add another one. `scripts/keep-migrations.sh` writes down all that are there, and then the hub doesn't build if one of them was changed. Run it before you publish a version.
- **Leave the file for connectors on `emilmuller.github.io` as it is**, unless you need your own. It tells services such as Notion which app someone connects, works with every hub and says nothing about your home. Passkeys belong to that address, so everyone would need new ones after a change.
- **Don't change what homes say to each other.** [Between homes](between-homes.md) says how to add something without breaking the connection to homes with other versions.

## Take over an official version

```
git remote add official https://github.com/emilmuller/privatehomehub
git fetch official --tags
git merge v1.2.0
```

Then publish your next version.

## Move a home

A home can move from the official version to yours and back, and keeps everything.

1. Install the other version over the one that is there:
   - On Linux, run the install command of the other version.
   - On Windows, or from another computer, install the app of the other version. Sign out, select **Set up a new hub**, and then the computer that has the hub.
2. Install the app of the same version on every computer. An app only accepts updates with the key that it was built with, so it can't change by itself.

The hub backs up its data first, and then checks that the new version works with it. If it doesn't, the hub returns to the previous version and its data.

A version can't open a home that was already used with a newer one. So before you move back to the official version, install one that is at least as new as the last one you merged. What only your version knows stays in the database, unused, until you return.
