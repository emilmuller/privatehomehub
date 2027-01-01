Private Home Hub

While this card is in a computer with the app, open "Set up a new hub" there and choose "Home Assistant Green". The app
then prepares the card, so that it recognizes your hub. Without that, a screen on the hub's computer shows a link that
you can enter in the app.

Put the card into the computer that should run your hub, connect it to your router with a cable, and turn it on. The
first start takes a few minutes, because it downloads the database.

If you want to sign in to its Linux with SSH, save your public key here as ssh-key.pub before the first start. Sign in
as root.

If the hub should be installed with options, such as --no-automatic-start, write them into a file options.txt. All of them
are in the answer of: homehub-server install --help
