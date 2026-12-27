# Text that is easy to read

These rules decide how text looks in the app: messages, emails, the assistant, documents and everything around them. They come from research, listed at the end, and from what the research leaves open.

## The rules

1. **Pages have no text sizes of their own.** They use a name from the type ramp in `hub-ui/src/style.rs`, such as `text_body`. `cargo test -p hub-wording` finds every place that doesn't.
2. **What people read from beginning to end is `text_reading`,** 16 px with 24 px lines, in a column no wider than `metrics.measure`, about 70 letters. That goes for messages, emails, answers, posts, the wiki, documents, and the fields where people write them.
3. **What people glance at is `text_body` or `text_caption`.** Names, buttons and settings are 14 px. Times and sizes are 12 px.
4. **A sentence that explains something is `text_note`,** as large as the name above it. It is there to be read, so it isn't small print. Only its color is quieter.
5. **Nothing is smaller than 12 px,** and `text_fine` is only for a number or a word in little room, such as a badge. Leave something out before you make it smaller.
6. **Grey text has a contrast of at least 5.5:1, and details at least 4.6:1.** `colors.rs` makes a grey darker, or lighter in dark mode, until that holds with every accent color, and a test checks it.
7. **What has a ground of its own brings its own colors.** A photo, a call, the accent color and the messages that somebody sent look the same by day and by night, so the colors of the app can't be read there: by day they are dark words in the dark. Draw what lies there in `over_photo`, `by_night`, `main_row`, `in_message` or `in_danger`, and ask for `cx.style()` inside. A style from outside still has the colors of the app. Something as large as the window goes in `over_window`, which does that by itself, and what lies above all else in `foremost`, which keeps the colors of where it was opened. `cargo test -p hub-wording` finds a style from outside, and `scripts/contrast.py` measures what a window shows.
8. **Everything follows the text size** that someone chose in Settings or in Windows. Use `letters` for text, `pt` for icons beside it, and `high` and `wide` for rows and lists with text in them. A fixed height cuts off larger text. A limit such as "with less room there is only one column" is `wide` too, because large text needs that room sooner.
9. **The reading font is a choice.** It is the font of the app until someone picks another one in Settings, Appearance. Every font gets the size at which it looks as large as Inter, because people read by the height of the small letters and not by the size. `Style::matched` does that. For a size that isn't in the ramp, use `for_reading`.
10. **The app has one look on every system,** which is that of macOS. Its font is San Francisco on a Mac and Inter everywhere else, which looks most like it. Large words and numbers use the display cut of the same font.
11. **A face is at least 28 px wide,** `LEAST_FACE`. A smaller one only shows that there is someone, but not who. Where a row has no room for that, make the row higher, or show fewer faces and how many more there are, as `tile_faces` does. The same goes for initials.
12. **Type a straight apostrophe.** Our fonts draw it as a typographic one between letters, also in what people write, and copying or searching still finds the straight one. After updating a font, run `scripts/apostrophes.py` on it.

## The type ramp

| Name | Size and line | For |
| --- | --- | --- |
| `text_reading` | 16/24 | Text that people read |
| `text_body`, `text_note`, `text_strong` | 14/20 | Names, buttons, settings, explanations |
| `text_caption` | 12/16 | Times, sizes, details |
| `text_fine` | 12/16 | A number or a word in little room |
| `text_code` | 13/20 | Code, commands, keys |
| `text_subtitle`, `text_title`, `text_display` | 16, 23, 48 | Headings and large numbers |

Size and line height belong together, so `letters` sets both. Headings in an answer or a document are 1.5, 1.25 and 1.1 times the reading size, and stand closer to the text below them than to the text above.

## Why

**Size matters most.** People read at full speed once the small letters, such as an x, are about 0.2 degrees high for the eye. Below that they slow down, and where that begins differs from person to person, between 0.15 and 0.3 degrees [1]. People sit about 73 cm from a desktop screen [2]. At that distance 14 px text in most fonts is at 0.15 degrees, which is the edge for people with good eyes. The small letters of Inter are taller than those of most fonts, 0.55 of its size and not 0.5, so 16 px of it is at 0.18, as 17 px of Segoe UI is. Web pages got easier to read and to understand up to 24 px [3]. We stop at 16 because larger letters also mean more scrolling and less in view, and offer up to 150 % in Settings.

**Lines of about 70 letters.** People understood more with 55 letters in a line than with 100, and found it easiest. Longer lines are read slightly faster, because the eyes go back less often [4]. 70 is between the two. The app had 100 before.

**Line height matters less.** Only very tight and very loose lines are worse [3]. Ours are 1.5 times the size, so that the eyes find the next line.

**No font is the best one for everyone.** In a study with 352 people and 16 fonts, each person read about 35 % faster in their fastest font than in their slowest one, but it was a different font for each of them. Part of that is chance, because each font was read only a few times. The font people liked best was their fastest one no more often than by chance [5]. Another study found next to no difference between fonts [6]. So we start with the font of the app, which has open letters and is drawn for the screen, and let everyone choose.

**Fonts made for dyslexia don't help on average.** A review of 15 studies found no effect [7]. We say so by not offering them as a remedy. Someone who likes one can install it and choose it. Atkinson Hyperlegible Next is there because its letters are hard to mistake for each other, such as I, l and 1, and Literata because it was made for long texts.

**Contrast matters for small text.** Large letters are read almost as fast at a tenth of the contrast, small ones aren't [8]. So the smaller a text is, the less we may take from its color. Text is 85 % black, or 85 % white in dark mode, as on a Mac: full black and full white look harsh. The grey of macOS is 50 % and has a contrast of 4:1 on a white page, which is too little for small letters. Ours is the same grey, only as much darker as it takes to be above the 4.5:1 that the guidelines for accessibility ask for.

**Light or dark is a preference.** People make slightly fewer mistakes with dark text on a light ground [9], but it differs from person to person and with the light in the room. The app follows the system.

**What we don't do:** justified text, which leaves gaps of different widths; more space between letters, which doesn't reliably help skilled readers [10]; long texts in italics or capitals; and marking the beginnings of words in bold, which made no difference in a test [11].

## Emails

An email that is only text, such as one that a person wrote in Outlook or Gmail, keeps the bold words, colors, lists and tables of the sender. Mail programs send text in very different sizes and fonts, often 13 px. So `hub-page` looks how high most of the small letters are and makes them as high as in all other text that people read. A heading or a footnote stays as many times larger or smaller. Lines are no longer than `metrics.measure`, and a reading font that someone chose counts more than the font of the sender (`Reading`).

Plain text often comes with a line break after every 72 letters or so. `from_plain` in `hub-mail` puts those lines together again, and keeps the breaks that the sender made.

An email that someone designed, such as a newsletter, keeps its own fonts and sizes. It grows with the text size setting, as far as the window is wide enough. What the design leaves open is in the font of the app, at 16 px with a line height of 1.5.

## Sources

1. Legge and Bigelow, [Does print size matter for reading?](https://pmc.ncbi.nlm.nih.gov/articles/PMC3428264), 2011
2. [Viewing distance and character size at a desktop screen](https://link.springer.com/10.1111/opo.13170)
3. Rello, Pielot and Marcos, [Make it big! The effect of font size and line spacing on online readability](https://editingresearch.byu.edu/?p=10398), 2016. 18 points are 24 px.
4. Dyson, [How physical text layout affects reading from screen](https://gwern.net/doc/design/typography/2004-dyson.pdf), 2004
5. Wallace and others, [Towards individuated reading experiences](https://jeffhuang.com/papers/Readability_TOCHI22.pdf), 2022
6. [Typeface and weight in reading on the web](https://www.visionsciences.org/presentation/?id=1032), Vision Sciences Society
7. [Fonts for dyslexia, a meta-analysis](https://strathprints.strath.ac.uk/97732/), 2026
8. Legge, Rubin and Luebker, [The role of contrast in normal vision](https://experts.umn.edu/en/publications/psychophysics-of-reading-v-the-role-of-contrast-in-normal-vision/), 1987
9. Mathôt, [Is bright text on a dark background a good idea?](https://cogsci.nl/blog/is-bright-text-on-a-dark-background-a-good-idea), a review of studies
10. [Letter spacing and reading](https://pmc.ncbi.nlm.nih.gov/articles/PMC3474730)
11. Snell, [No, Bionic Reading does not work](https://research.vu.nl/en/publications/no-bionic-reading-does-not-work/), 2024

Also: [Microsoft on type in Windows apps](https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/typography), [Nielsen Norman Group on headings](https://www.nngroup.com/articles/layer-cake-pattern-scanning/) and [Beier and Oderkerk on letter shapes](https://journals.uc.edu/index.php/vl/article/download/4654/3510/5608).
