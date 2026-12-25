-- From here on, a contact is only for whoever adds it until they share it. The day this happened is in the list of
-- migrations, and whoever added contacts before hears that everyone at home can see them.
comment on table contacts is
    'How to reach people and businesses outside the home, such as a colleague, a doctor, a school, a friend or a plumber. They are on the page People under Contacts. The name is in entities, which has a row with the same id and the kind contact. Whoever lives here is in people, and has a row here too, with the id of the person, for their phone number and the like. A contact is in the database of those who can see it: in private until whoever added it shares it. Do not copy one into another database: use contacts.change in use_hub, which moves it.';
