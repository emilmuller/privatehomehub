# Does the search find the right thing?

Two made-up homes with what lies around in them, and questions whose answers are known. No AI is needed, so a run
costs nothing.

- `practice.json` is the one to improve on.
- `held_out.json` shows whether an improvement holds for another home. Whoever works on the search runs it and looks at
  the numbers only. Once somebody has tuned the search to it, it says nothing any more.

## What is in a file

- `viewers`: who may see which audiences.
- `texts`: everything there is, each with its audience.
- `questions`: `who` looks for `words`, and any of the texts in `find` is right. `tests` says what makes it hard:

| tests | |
|---|---|
| `exact`, `number`, `name` | The words are there. Searching by meaning must not make this worse. |
| `compound` | Part of a longer Norwegian word, or the other way round. |
| `typo` | Letters in the wrong place. |
| `language` | Asked in one language, written in the other. |
| `synonym`, `meaning` | Other words for it, or something that only follows from it. |
| `chat` | Said in passing, in a chat. |
| `none` | It is nowhere. The best result is an empty one. |
| `elses` | Somebody else has it, and `who` may not see it. The best result is an empty one. |

## What to count

1. Texts of an audience that `who` may not see. One is a failure of the whole run, whatever the other numbers say.
2. How often the first hit is right, and how often one of the first five is, for each kind of question.
3. How many hits come for `none` and `elses`. They cost tokens and mislead.
4. How often a hit from a person's own audience comes when the answer is in the home. It makes a conversation private,
   and the AI then has to ask before it changes anything that the family shares.

A home has thousands of texts, not eighty. Add others around them to see whether the numbers hold.

## Where simple searches are

BM25 on the title and the text, without stemming, the first five hits:

| | first is right | in the first five |
|---|---|---|
| practice, whole words | 28 % | 41 % |
| practice, groups of four letters | 46 % | 57 % |
| held out, whole words | 22 % | 32 % |
| held out, groups of four letters | 38 % | 60 % |

Letters find the compounds and the typos. What is left is nearly all `language`, `synonym` and `meaning`.

## Which model

`models.py` compares models that read texts for the search, and ones that put the hits in a better order, on a computer
with a graphics card. It needs [uv](https://docs.astral.sh/uv/) and nothing else.
