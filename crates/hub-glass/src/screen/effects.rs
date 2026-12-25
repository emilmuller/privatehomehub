//! What Windows may do with a picture while it puts together the screen, described the way Direct2D wants it.

use std::cell::RefCell;

use windows::{
    Foundation::{IPropertyValue, PropertyValue},
    Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl},
    UI::Composition::{CompositionEffectFactory, CompositionEffectSourceParameter, Compositor},
    Win32::{
        Foundation::{E_BOUNDS, E_NOTIMPL},
        System::WinRT::Graphics::Direct2D::{
            GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
        },
    },
    core::{GUID, HSTRING, Interface, PCWSTR, Result, implement},
};

use crate::Through;

enum Value {
    Number(f32),
    Numbers(Vec<f32>),
    Choice(u32),
    Yes(bool),
}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    name: RefCell<HSTRING>,
    id: GUID,
    values: Vec<Value>,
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

    /// Only for effects that change while they are shown, and none does.
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.values.len() as u32)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        match self.values.get(index as usize).ok_or(E_BOUNDS)? {
            Value::Number(number) => PropertyValue::CreateSingle(*number)?,
            Value::Numbers(numbers) => PropertyValue::CreateSingleArray(numbers)?,
            Value::Choice(choice) => PropertyValue::CreateUInt32(*choice)?,
            Value::Yes(yes) => PropertyValue::CreateBoolean(*yes)?,
        }
        .cast()
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.from.get(index as usize).cloned().ok_or_else(|| E_BOUNDS.into())
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.from.len() as u32)
    }
}

fn effect(name: &str, id: u128, values: Vec<Value>, from: Vec<IGraphicsEffectSource>) -> IGraphicsEffectSource {
    let effect: IGraphicsEffect =
        Effect { name: RefCell::new(HSTRING::from(name)), id: GUID::from_u128(id), values, from }.into();
    effect.cast().expect("an effect is a source")
}

pub fn given(name: &str) -> IGraphicsEffectSource {
    CompositionEffectSourceParameter::Create(&HSTRING::from(name)).and_then(|given| given.cast()).expect("a source")
}

/// How exact Direct2D blurs, and what it does at the edge.
const BALANCED: u32 = 1;
const HARD: u32 = 1;
/// Colors that are multiplied with their alpha.
const MULTIPLIED: u32 = 1;

/// `by` is the standard deviation. What is beyond the edge of the picture looks like the edge.
pub fn blur(name: &str, by: f32, from: IGraphicsEffectSource) -> IGraphicsEffectSource {
    let values = vec![Value::Number(by), Value::Choice(BALANCED), Value::Choice(HARD)];
    effect(name, 0x1feb6d69_2fe6_4ac9_8c58_1d7f93e7a6a5, values, vec![from])
}

pub fn through(name: &str, through: Through, from: IGraphicsEffectSource) -> IGraphicsEffectSource {
    let (mix, more) = through.mix();
    // A row for each part of what comes in, with red, green, blue and alpha of what comes out. What is added goes along with
    // alpha, so that nothing is added where there is nothing.
    let mut rows = [[0.; 4]; 5];
    for (from, row) in rows.iter_mut().take(3).enumerate() {
        *row = [mix[0][from], mix[1][from], mix[2][from], 0.];
    }
    rows[3] = [more, more, more, 1.];
    let values = vec![Value::Numbers(rows.concat()), Value::Choice(MULTIPLIED), Value::Yes(true)];
    effect(name, 0x921f03d6_641c_47df_852d_b4bb6153ae11, values, vec![from])
}

pub fn flood(name: &str, color: [f32; 4]) -> IGraphicsEffectSource {
    effect(name, 0x61c23c20_ae69_4d8e_94cf_50078df638f2, vec![Value::Numbers(color.to_vec())], vec![])
}

/// `both * a * b + a_share * a + b_share * b + more`
pub fn mixed(
    name: &str,
    [both, a_share, b_share, more]: [f32; 4],
    a: IGraphicsEffectSource,
    b: IGraphicsEffectSource,
) -> IGraphicsEffectSource {
    let values = vec![Value::Numbers(vec![both, a_share, b_share, more]), Value::Yes(false)];
    effect(name, 0xfc151437_049a_4784_a24a_f1c4daf20987, values, vec![a, b])
}

pub fn factory(compositor: &Compositor, effect: &IGraphicsEffectSource) -> Result<CompositionEffectFactory> {
    compositor.CreateEffectFactory(&effect.cast::<IGraphicsEffect>()?)
}
