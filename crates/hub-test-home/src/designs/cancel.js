function view({ cake = "They still get the cake" }) {
    const gets_cake = cake === "They still get the cake";
    const rose = `Hi Rose! Leo has a stomach bug, so we have to stay at home on Saturday. ${gets_cake ? "The cake is ready. Can Tom pick it up on his way? It will be outside our door from 14:00." : "We'll eat the cake for you, and bake a new one when everyone is well again."} Have a lovely dinner!`;
    const tom = "Hi Tom! We can't come on Saturday, Leo is ill. Could you pick up the cake at our place on your way to Rose? It's outside the door from 14:00.";
    return [
        tabs("cake", ["They still get the cake", "We keep the cake"]),
        message_to("Rose", rose, { phone: "+47 00 00 02 31" }),
        gets_cake && message_to("Tom", tom),
    ];
}
