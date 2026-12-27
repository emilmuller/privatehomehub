-- What the AI found out about using a website or a table stands among the other pages of the wiki, and what people want it to
-- do is with the assistant. So these pages are in a folder of their own, unless somebody has moved them.
update pages set folder = 'Websites and tables'
    where folder = 'Instructions' and (applies_to like 'site/%' or applies_to like 'table/%');
