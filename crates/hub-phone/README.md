# The phone apps: paused

Emil stopped this on 2026-12-23. The Windows app guides everything else and is not done yet. Do not go on with the phone apps, this crate included, until Emil says so.

**What Emil said:** the family uses iPhones. Emil has a Mac and an Apple developer account (whether it is the paid one is not confirmed), and the app can be built there later. Android stays in the plan, after the iPhone.

**What Emil wants from it later:** it should "integrate and sync with the iPhone somehow". Read as: photos from the phone arrive in the hub by themselves, albums and favorites stay in step where the phone allows it, and space can be freed on the phone once the hub safely has the originals. Deleting on one side must never surprise anybody on the other.

**Where it stands.** It exists only on the branch `claude/project-thread-h82oxt`, and nothing of it is on main. Commit 86260a1 is the version from before main was merged in. The newest one has main at 36d2ec1 in it and was never compiled successfully: `hub-papers` on main did not fit `hub-files` at that moment, which has nothing to do with the phones.

- `hub-phone` finds hubs, signs in, and has chats, calendar, photos to look at, reminders and notices, also without a connection. Its test with two phones and a complete hub passed. Afterwards the Android logging was taken out and the code formatted. It compiled, but the test did not run again.
- The Swift side of it could be generated. Nothing was ever built for iOS, and there is no app yet.
- The plan and the open questions are in `docs/architecture.md`, under "The iPhone app".

**It also changes code that the Windows app uses.** Look at this again before it goes to main:

- `hub-client`: a search for hubs that the phone brings along, a name for the device, starting without the hub, and lost connections noticed sooner on Linux and Android.
- `hub-messenger`: the loop tries again at once when somebody writes. `rows` moved here from `hub-messages-ui`, and `words` is new.
- `hub-messages-ui` uses those two. This was not compiled after its last fix.

**Checked so far about photos on iOS.** Apps can set favorites, change albums and delete photos through PhotoKit's change requests. Since iOS 26.1, PhotoKit can upload photos in the background with an extension. Not found out yet: whether that works with a hub at home that has its own certificate and wants every request signed. The core cannot upload photos yet.

**What the hub expects about photos that move** (from the thread that builds the storage, on main since 20053c8, not tried from here):

- iPhone: upload both halves of a Live Photo unchanged, the photo and the .mov, into the same space and folder, in any order. The hub pairs them by the content identifier Apple writes into both.
- Android: upload the one file unchanged. The hub finds the video inside. Never convert or strip anything.
- `WallPhoto.moves` says that a photo moves, `GET /files/{id}/motion` gives the video (with ranges), and `DELETE /files/{id}?whole=true` moves both halves to the trash.
- `WallPhoto.alike` says how many nearly equal photos are behind one, and `GET /files/{id}/alike` lists them.
