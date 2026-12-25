//! Effects that Windows may put on what is behind a window, described the way Direct2D wants them.

use std::cell::RefCell;

use windows::{
    Foundation::{IPropertyValue, PropertyValue},
    Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl},
    UI::Composition::{CompositionEffectFactory, CompositionEffectSourceParameter, Compositor},
    Win32::System::WinRT::Graphics::Direct2D::{
        GRAPHICS_EFFECT_PROPERTY_MAPPING, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT, IGraphicsEffectD2D1Interop,
        IGraphicsEffectD2D1Interop_Impl,
    },
};
use windows_core::{GUID, HSTRING, Interface, PCWSTR, Result, implement};

#[derive(Clone)]
pub enum Value {
    Number(f32),
    Numbers(Vec<f32>),
    Choice(u32),
    Yes(bool),
}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    name: RefCell<HSTRING>,
    id: GUID,
    values: Vec<(&'static str, Value)>,
    from: Vec<IGraphicsEffectSource>,
}

impl IGraphicsEffectSource_Impl for Effect_Impl {}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }

    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }

    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        let name = unsafe { name.to_string() }.unwrap_or_default();
        let Some(at) = self.values.iter().position(|(known, _)| *known == name) else {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        };
        unsafe {
            *index = at as u32;
            *mapping = GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT;
        }
        Ok(())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.values.len() as u32)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        let Some((_, value)) = self.values.get(index as usize) else {
            return Err(windows::Win32::Foundation::E_BOUNDS.into());
        };
        match value {
            Value::Number(number) => PropertyValue::CreateSingle(*number)?,
            Value::Numbers(numbers) => PropertyValue::CreateSingleArray(numbers)?,
            Value::Choice(choice) => PropertyValue::CreateUInt32(*choice)?,
            Value::Yes(yes) => PropertyValue::CreateBoolean(*yes)?,
        }
        .cast()
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.from.get(index as usize).cloned().ok_or_else(|| windows::Win32::Foundation::E_BOUNDS.into())
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.from.len() as u32)
    }
}

pub fn effect(
    name: &str,
    id: u128,
    values: Vec<(&'static str, Value)>,
    from: Vec<IGraphicsEffectSource>,
) -> IGraphicsEffectSource {
    let effect: IGraphicsEffect =
        Effect { name: RefCell::new(HSTRING::from(name)), id: GUID::from_u128(id), values, from }.into();
    effect.cast().expect("an effect is a source")
}

pub fn given(name: &str) -> IGraphicsEffectSource {
    CompositionEffectSourceParameter::Create(&HSTRING::from(name)).and_then(|given| given.cast()).expect("a source")
}

pub fn blur(name: &str, by: f32, from: IGraphicsEffectSource) -> IGraphicsEffectSource {
    let values =
        vec![("BlurAmount", Value::Number(by)), ("Optimization", Value::Choice(1)), ("BorderMode", Value::Choice(1))];
    effect(name, 0x1feb6d69_2fe6_4ac9_8c58_1d7f93e7a6a5, values, vec![from])
}

/// `matrix` says where each point goes.
pub fn moved(name: &str, matrix: [f32; 6], from: IGraphicsEffectSource) -> IGraphicsEffectSource {
    let values = vec![
        ("InterpolationMode", Value::Choice(1)),
        ("BorderMode", Value::Choice(1)),
        ("TransformMatrix", Value::Numbers(matrix.to_vec())),
        ("Sharpness", Value::Number(0.)),
    ];
    effect(name, 0x6aa97485_6354_4cfc_908c_e4a74f62c96c, values, vec![from])
}

pub fn vivid(name: &str, by: f32, from: IGraphicsEffectSource) -> IGraphicsEffectSource {
    effect(name, 0x5cb2d9cf_327d_459f_a0ce_40c0b2086bf7, vec![("Saturation", Value::Number(by))], vec![from])
}

pub fn flood(name: &str, color: [f32; 4]) -> IGraphicsEffectSource {
    effect(name, 0x61c23c20_ae69_4d8e_94cf_50078df638f2, vec![("Color", Value::Numbers(color.to_vec()))], vec![])
}

/// `both * a * b + a_share * a + b_share * b + more`
pub fn mixed(
    name: &str,
    [both, a_share, b_share, more]: [f32; 4],
    a: IGraphicsEffectSource,
    b: IGraphicsEffectSource,
) -> IGraphicsEffectSource {
    let values =
        vec![("Coefficients", Value::Numbers(vec![both, a_share, b_share, more])), ("ClampOutput", Value::Yes(false))];
    effect(name, 0xfc151437_049a_4784_a24a_f1c4daf20987, values, vec![a, b])
}

pub fn color_matrix(name: &str, numbers: [f32; 20], from: IGraphicsEffectSource) -> IGraphicsEffectSource {
    let values = vec![
        ("ColorMatrix", Value::Numbers(numbers.to_vec())),
        ("AlphaMode", Value::Choice(1)),
        ("ClampOutput", Value::Yes(false)),
    ];
    effect(name, 0x921f03d6_641c_47df_852d_b4bb6153ae11, values, vec![from])
}

pub fn displaced(
    name: &str,
    by: f32,
    from: IGraphicsEffectSource,
    map: IGraphicsEffectSource,
) -> IGraphicsEffectSource {
    let values =
        vec![("Amount", Value::Number(by)), ("XChannelSelect", Value::Choice(0)), ("YChannelSelect", Value::Choice(1))];
    effect(name, 0xedc48364_0417_4111_9450_43845fa9f890, values, vec![from, map])
}

pub fn factory(compositor: &Compositor, effect: &IGraphicsEffectSource) -> Result<CompositionEffectFactory> {
    let effect: IGraphicsEffect = effect.cast()?;
    let factory = compositor.CreateEffectFactory(&effect)?;
    let status = factory.LoadStatus()?;
    if status.0 != 0 {
        eprintln!("  load status {} error {:?}", status.0, factory.ExtendedError()?);
    }
    Ok(factory)
}
