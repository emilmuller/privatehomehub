-- Sometimes it takes a question and its answer to say something, and it goes with either of them.
alter table kept drop constraint kept_memo_whose_key;
alter table kept add unique nulls not distinct (memo, whose, message);
