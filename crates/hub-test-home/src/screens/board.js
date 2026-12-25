const replaces = "posts";
function view() {
    const all = sql`select id, text, pinned from notices order by pinned desc, id desc`;
    return [
        form([field("text", "", { placeholder: "Write a notice" })], "add", { button: "Post" }),
        list(all.map(n => ({
            title: n.text, tags: n.pinned ? ["Pinned"] : [],
            buttons: [
                button(n.pinned ? "Unpin" : "Pin", act("pin", { id: n.id, pinned: !n.pinned })),
                button("Delete", act("remove", { id: n.id }), { icon: "delete" }),
            ],
        }))),
    ];
}
const actions = {
    add({ text }) { sql`insert into notices (text) values (${text})`; },
    pin({ id, pinned }) { sql`update notices set pinned = ${pinned} where id = ${id}`; },
    remove({ id }) { sql`delete from notices where id = ${id}`; },
};
