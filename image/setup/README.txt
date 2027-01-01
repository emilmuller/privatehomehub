Private Home Hub

This card, or this USB stick, turns a small computer into your hub. While it is in a computer with the app, open "Set up
a new hub" there and choose "Home Assistant Green". The app then prepares it, so that it recognizes your hub, and shows
what to do next. Without the app, a screen on the hub's computer shows a link that you can enter in the app later.

Put the card into the computer that should run your hub, connect it to your router with a cable, and turn it on. The
first start takes a few minutes, because it downloads the database.

The hub runs from this card, and what was on the computer stays as it is. To install the hub on the computer's own
storage instead, add an empty file named own-storage.txt here before the first start. That deletes everything that is
stored on that computer, such as Home Assistant, and you can remove the card afterwards.

If you want to sign in to its Linux with SSH, save your public key here as ssh-key.pub before the first start. Sign in
as root.

If the hub should be installed with options, such as --no-automatic-start, write them into a file options.txt. All of them
are in the answer of: homehub-server install --help
