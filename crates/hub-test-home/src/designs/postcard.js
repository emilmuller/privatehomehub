function view() {
    const photos = sql`select id, name from entities where kind = 'photo' and name in ('IMG_4249.jpg', 'IMG_4250.jpg', 'IMG_4252.jpg') order by name = 'IMG_4250.jpg' desc, name`;
    if (!photos.length) return empty("No photos yet", { icon: "photos" });
    return html`<div class="relative overflow-hidden rounded-3xl">
        <photo id=${photos[0].id} class="h-80 w-full" />
        <div class="absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/85 via-black/55 to-transparent p-6 pt-24 text-white">
            <div class="text-3xl font-semibold">Hello from the Alps</div>
            <div class="mt-1 text-white/80">Four days of snow, sun and a very happy dog</div>
            <div class="mt-4 flex gap-2">${photos.slice(1).map(photo => html`<photo id=${photo.id} class="size-16 rounded-xl border-2 border-white/70" />`)}</div>
        </div>
    </div>`;
}
