-- What a helper did outside of its conversation, for people to see below the answer that is based on its report.
alter table inbox add effects jsonb;
-- What it did belongs to the conversation that it worked for, so that all of it can be undone at once.
update backs b set conversation_id = c.parent_id
from conversations c
where c.id = b.conversation_id and c.kind = 'helper' and c.parent_id is not null;
