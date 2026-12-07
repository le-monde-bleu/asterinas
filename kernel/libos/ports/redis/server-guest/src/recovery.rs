// SPDX-License-Identifier: MPL-2.0
use wasmi::{Caller, Error, Extern, Linker, core::HostError};

#[derive(Debug)]
struct LongJump {
    target: i32,
    value: i32,
}

impl core::fmt::Display for LongJump {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Lua non-local jump")
    }
}

impl HostError for LongJump {}

fn memory(caller: &Caller<'_, crate::State<'_>>) -> Result<wasmi::Memory, Error> {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| Error::new("missing guest memory"))
}

fn global(caller: &Caller<'_, crate::State<'_>>, name: &str) -> Result<wasmi::Global, Error> {
    caller
        .get_export(name)
        .and_then(Extern::into_global)
        .ok_or_else(|| Error::new("missing guest global"))
}

fn i32_global(caller: &Caller<'_, crate::State<'_>>, name: &str) -> Result<i32, Error> {
    global(caller, name)?
        .get(caller)
        .i32()
        .ok_or_else(|| Error::new("expected i32 global"))
}

fn invoke(
    mut caller: Caller<'_, crate::State<'_>>,
    index: i32,
    left: i32,
    right: i32,
) -> Result<(), Error> {
    let table = caller
        .get_export("__indirect_function_table")
        .and_then(Extern::into_table)
        .ok_or_else(|| Error::new("missing guest table"))?;
    let entry = table
        .get(&caller, index as u32)
        .and_then(|value| value.funcref().copied())
        .and_then(|reference| reference.func().copied())
        .ok_or_else(|| Error::new("invalid Lua protected callback"))?;
    let callback = entry.typed::<(i32, i32), ()>(&caller)?;
    let stack = global(&caller, "__stack_pointer")?;
    let saved_stack = stack.get(&caller);
    if let Err(error) = callback.call(&mut caller, (left, right)) {
        let Some(jump) = error.downcast_ref::<LongJump>() else {
            return Err(error);
        };
        stack
            .set(&mut caller, saved_stack)
            .map_err(|_| Error::new("cannot restore guest stack"))?;
        for (name, value) in [("__THREW__", jump.target), ("__threwValue", jump.value)] {
            let address = i32_global(&caller, name)? as u32 as usize;
            memory(&caller)?
                .write(&mut caller, address, &value.to_le_bytes())
                .map_err(|_| Error::new("invalid jump result address"))?;
        }
    }
    Ok(())
}

pub fn install(linker: &mut Linker<crate::State<'_>>) -> Result<(), Error> {
    linker.func_wrap("env", "invoke_vii", invoke)?;
    linker.func_wrap(
        "env",
        "emscripten_longjmp",
        |target: i32, value: i32| -> Result<(), Error> {
            Err(Error::host(LongJump {
                target,
                value: if value == 0 { 1 } else { value },
            }))
        },
    )?;
    linker.func_wrap(
        "env",
        "__wasm_setjmp",
        |mut caller: Caller<'_, crate::State<'_>>,
         address: i32,
         label: i32,
         frame: i32|
         -> Result<(), Error> {
            let mut bytes = [0; 8];
            bytes[..4].copy_from_slice(&label.to_le_bytes());
            bytes[4..].copy_from_slice(&frame.to_le_bytes());
            memory(&caller)?
                .write(&mut caller, address as u32 as usize, &bytes)
                .map_err(|_| Error::new("invalid jump buffer"))
        },
    )?;
    linker.func_wrap(
        "env",
        "__wasm_setjmp_test",
        |caller: Caller<'_, crate::State<'_>>, address: i32, frame: i32| -> Result<i32, Error> {
            let mut bytes = [0; 8];
            memory(&caller)?
                .read(&caller, address as u32 as usize, &mut bytes)
                .map_err(|_| Error::new("invalid jump buffer"))?;
            let saved_frame = i32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
            Ok(if saved_frame == frame {
                i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
            } else {
                0
            })
        },
    )?;
    linker.func_wrap(
        "env",
        "setTempRet0",
        |mut caller: Caller<'_, crate::State<'_>>, value: i32| caller.data_mut().temp_ret = value,
    )?;
    linker.func_wrap(
        "env",
        "getTempRet0",
        |caller: Caller<'_, crate::State<'_>>| caller.data().temp_ret,
    )?;
    Ok(())
}
