fn to_light(colour: vec3<f32>) -> vec3<f32> {
    return select(pow((colour + 0.055) / 1.055, vec3(2.4)), colour / 12.92, colour <= vec3(0.04045));
}

fn to_colour(light: vec3<f32>) -> vec3<f32> {
    let clean = clamp(light, vec3(0.0), vec3(1.0));
    return select(1.055 * pow(clean, vec3(1.0 / 2.4)) - 0.055, clean * 12.92, clean <= vec3(0.0031308));
}

fn brightness(colour: vec3<f32>) -> f32 {
    return dot(colour, vec3(0.2126, 0.7152, 0.0722));
}
