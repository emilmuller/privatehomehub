function view() {
    const tomorrow = add_days(today, 1);
    return html`<boarding-pass from="OSL" from_city="Oslo" to="LIS" to_city="Lisbon" who="Alice and Bob" flight="TP 761" gate="D7" seat="14A, 14B"
        boards="${tomorrow}T09:40" departs="${tomorrow}T10:20" arrives="${tomorrow}T13:35" />`;
}
