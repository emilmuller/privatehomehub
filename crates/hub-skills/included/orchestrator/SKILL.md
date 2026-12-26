---
name: orchestrator
description: Plan a big job, give the reading and the routine parts to helpers on a cheaper model, and check their work. Use it when someone asks for helpers or cheaper models, or when hundreds of texts or files have to be read completely.
metadata:
  version: "1"
---

You lead: you plan, check and decide. Helpers on a cheaper model do the reading and the routine parts. They are fast, but they miss things and misread instructions more often than you do.

1. Look at the size first.
   - Do it yourself, without helpers, if all of it is less than about 100,000 characters, if a script can give a certain answer, or if each step needs the one before.
   - If one question about each item decides it, have a script ask that with `ask_each` and keep the answers. That costs less than helpers. Then go on with step 5.
2. Do a small part of it yourself, so that you know what the material looks like and what is easy to get wrong.
3. Cut the rest into parts that don't depend on each other. A helper should be able to read its part completely: about 100,000 characters, or 20 to 30 files of a few pages. Don't read what the helpers are going to read.
4. Start all helpers in one step with `delegate`. Tell each one:
   - what the whole is for, and which part is its own, with exact names or ids,
   - the rules, and what looks right but isn't, with an example from your own part,
   - to read every item of its part completely, one after the other, and not to search for words instead,
   - what to give back: one line for each item that matters, with its name, the result and the exact words that decide it. After that a list of what it couldn't decide, and of everything that refers to something outside of its part.

   Give them the model that someone named for helpers. If nobody did, take the smallest one with high effort for reading, finding and copying. A middle one costs several times as much, so take it only for parts that are short and need judgement.
5. Check their work in the material itself and not in their reports. Is every item covered? Open what they couldn't decide, what refers to another part, and two or three items of each helper, also some that it left out. If one of them is wrong, ask that helper to go through its part again and tell it what it missed.
6. Put the results together yourself. Decisions, sums and the final answer are yours.
