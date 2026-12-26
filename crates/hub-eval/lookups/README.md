# Does the search find the right thing?

Four made-up homes with what lies around in them, and questions whose answers are known. No AI is needed, so a run
costs nothing.

- `practice.json` is the one to improve on.
- `names.json` is another one to improve on. It has the same kinds of facts about several people, and most questions name
  one of them.
- `lived_in.json` is the test home, with everything that stands on the shelves of Bob and the family there, as the hub
  itself writes it: 95 photos, 91 mails, devices, tasks. Improve on this one too. It shows what a real home is full of,
  and that is mostly short.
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
| `who` | Others have the same kind of thing, and there are other things about the same person. |
| `unnamed` | The question names somebody, and the text calls them something else. |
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

## Where the hub's search is

`cargo run --release -p hub-search --example lookups with bge-m3` asks the hub's own search, with what the model said
about the texts taken from `vectors/`. Without `with …` only the words count, `show` says what went wrong, and `tune`
looks for better weights.

How often the first hit is right, and one of the first five:

| | practice | names | lived in | held out |
|---|---|---|---|---|
| words only | 41 %, 46 % | 33 %, 63 % | 56 %, 77 % | 38 %, 42 % |
| bekko-embedding-v1-a25m, on any device | 80 %, 98 % | 78 %, 89 % | 80 %, 95 % | 72 %, 88 % |
| bge-m3, on a stronger one | 89 %, 100 % | 74 %, 89 % | 80 %, 93 % | 78 %, 94 % |

What was tried for questions with a name, and helped neither model: counting the name more than other words, counting a
text less that does not mention it or that names somebody else, and taking the part of the meaning away that all texts
about that person share. What helped is that two texts that both fit well are not equal: of all the notes about somebody,
the one that answers the question is a little closer.

What helped every model is to take away what all questions have in common, and what all texts have in common
(`hub-search/src/center.rs`). By meaning alone, the first hit of bge-m3 is right for 82 % of the questions in `lived_in`
instead of 72 %. And the same numbers now say the same for every model, so nobody has to find them out for a new one.

Without an answer, there were five to eight weak hits, and now there are two to seven. Leaving out more would also leave
out one in ten right ones, and the AI can tell a weak hit from a good one. What is left are mostly names with nothing
around them, such as a folder “House” for the question “mortgage”.

## Which model

`models.py` compares models that read texts for the search, and ones that put the hits in a better order, on a computer
with a graphics card. It needs [uv](https://docs.astral.sh/uv/) and nothing else. On 24 December 2026, by meaning alone:

| | first, practice | first, held out | texts a second on 4 threads | memory |
|---|---|---|---|---|
| bekko-embedding-v1-a8m | 67 % | 65 % | 106 | 360 MB |
| bekko-embedding-v1-a25m | 75 % | 71 % | 32 | 420 MB |
| multilingual-e5-small | 61 % | 55 % | 54 | 820 MB |
| granite-embedding-97m-multilingual-r2 | 54 % | 58 % | 37 | 340 MB |
| granite-embedding-311m-multilingual-r2 | 77 % | 75 % | 8 | 880 MB |
| embeddinggemma-2 | 84 % | 74 % | 6 | 1070 MB |
| bge-m3 | 84 % | 83 % | 4 | 1320 MB |
| Qwen3-Embedding-4B | 79 % | 83 % | needs a graphics card | |

A model that reranks only helps if it is a good one. On top of bge-m3, the first hit is right this often, and putting 20
hits in order takes this long:

| | practice | held out | graphics card | 4 threads |
|---|---|---|---|---|
| none | 84 % | 83 % | | |
| bge-reranker-v2-m3 | 89 % | 89 % | 9 ms | 1.9 s |
| Qwen3-Reranker-4B | 89 % | 91 % | 124 ms | |
| lupe-multilingual-reranker-small | 85 % | 78 % | 12 ms | 0.4 s |
| Horizon multilingual-reranker-small | 84 % | 77 % | 11 ms | 0.4 s |
| Qwen3-Reranker-0.6B | 77 % | 75 % | 28 ms | 8.9 s |

One question is 1.6 points, so small differences say little.
