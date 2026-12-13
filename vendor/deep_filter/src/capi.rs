use std::boxed::Box;
use std::ffi::{c_char, c_float, c_uint, CStr, CString};
use std::path::PathBuf;
use std::str::FromStr;

use crossbeam_channel::TryRecvError;
use ndarray::prelude::*;

use crate::logging::*;
use crate::tract::*;

pub struct DFState {
    m: crate::tract::DfTract,
    logger: Option<DfLogReceiver>,
}

impl DFState {
    fn new(model_path: &str, channels: usize, atten_lim: f32, log_level: Option<&str>) -> Self {
        let logger = if let Some(level) = log_level {
            let (logger, log_receiver) =
                DfLogger::build(log::Level::from_str(level).expect("Could not parse log level"));
            init_logger(logger);
            Some(log_receiver)
        } else {
            None
        };
        let mut r_params = RuntimeParams::default_with_ch(channels); 
        r_params = r_params.with_atten_lim(atten_lim).with_thresholds(
            -15.0f32,  
            35.0f32,   
            35.0f32,   
        );
        r_params = r_params.with_post_filter(0.0f32);  
        r_params = r_params.with_mask_reduce(ReduceMask::MAX);  
        let df_params =
            DfParams::new(PathBuf::from(model_path)).expect("Could not load model from path");
        let m =
            DfTract::new(df_params, &r_params).expect("Could not initialize DeepFilter runtime.");
        DFState { m, logger }
    }
    
    fn get_next_log_message(&mut self) -> Option<String> {
        if let Some(logger) = self.logger.as_ref() {
            match logger.try_recv() {
                Ok(m) => {
                    let mut prefix: String = String::new();
                    if let Some(module) = m.2 {
                        prefix.push_str(&module);
                        if let Some(lineno) = m.3 {
                            prefix.push(':');
                            prefix.push_str(&lineno.to_string())
                        }
                    }
                    let mut message = m.0.as_str().to_owned() + " | " + &m.1;
                    if !prefix.is_empty() {
                        message = prefix + " | " + &message
                    }
                    return Some(message);
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    eprintln!("DF logger disconnected unexpectetly!");
                    return None;
                }
            }
        }
        None
    }
    fn boxed(self) -> Box<DFState> {
        Box::new(self)
    }
}









#[no_mangle]
pub unsafe extern "C" fn df_create(
    path: *const c_char,
    
    atten_lim: f32,
    log_level: *const c_char,
) -> *mut DFState {
    let c_str = CStr::from_ptr(path);
    let path = c_str.to_str().unwrap();
    let log_level = if log_level.is_null() {
        None
    } else {
        match CStr::from_ptr(log_level).to_str() {
            Ok(a) => Some(a),
            Err(e) => {
                eprintln!("Could not parse log_level {}", e);
                None
            }
        }
    };
    let df = DFState::new(path, 1, atten_lim, log_level);
    Box::into_raw(df.boxed())
}


#[no_mangle]
pub unsafe extern "C" fn df_get_frame_length(st: *mut DFState) -> usize {
    let state = st.as_mut().expect("Invalid pointer");
    state.m.hop_size
}


#[no_mangle]
pub unsafe extern "C" fn df_next_log_msg(st: *mut DFState) -> *mut c_char {
    let state = st.as_mut().expect("Invalid pointer");
    let msg = state.get_next_log_message();
    if let Some(msg) = msg {
        let c_msg = CString::new(msg).expect("Failed to convert log message to CString");
        c_msg.into_raw()
    } else {
        std::ptr::null_mut()
    }
}

#[no_mangle]
pub unsafe extern "C" fn df_free_log_msg(ptr: *mut c_char) {
    let _ = CString::from_raw(ptr);
}





#[no_mangle]
pub unsafe extern "C" fn df_set_atten_lim(st: *mut DFState, lim_db: f32) {
    let state = st.as_mut().expect("Invalid pointer");
    state.m.set_atten_lim(lim_db)
}





#[no_mangle]
pub unsafe extern "C" fn df_set_post_filter_beta(st: *mut DFState, beta: f32) {
    let state = st.as_mut().expect("Invalid pointer");
    state.m.set_pf_beta(beta)
}










#[no_mangle]
pub unsafe extern "C" fn df_process_frame(
    st: *mut DFState,
    input: *mut c_float,
    output: *mut c_float,
) -> c_float {
    let state = st.as_mut().expect("Invalid pointer");
    let input = ArrayView2::from_shape_ptr((1, state.m.hop_size), input);
    let output = ArrayViewMut2::from_shape_ptr((1, state.m.hop_size), output);

    state.m.process(input, output).expect("Failed to process DF frame")
}















#[no_mangle]
pub unsafe extern "C" fn df_process_frame_raw(
    st: *mut DFState,
    input: *mut c_float,
    out_gains_p: *mut *mut c_float,
    out_coefs_p: *mut *mut c_float,
) -> c_float {
    let state = st.as_mut().expect("Invalid pointer");
    let input = ArrayView2::from_shape_ptr((1, state.m.n_freqs), input);
    state.m.set_spec_buffer(input).expect("Failed to set input spectrum");
    let (lsnr, gains, coefs) = state.m.process_raw().expect("Failed to process DF spectral frame");
    let mut out_gains = ArrayViewMut2::from_shape_ptr((1, state.m.nb_erb), *out_gains_p);
    let mut out_coefs =
        ArrayViewMut4::from_shape_ptr((1, state.m.df_order, state.m.nb_df, 2), *out_coefs_p);
    if let Some(gains) = gains {
        out_gains.assign(&gains.to_array_view().unwrap());
    } else {
        *out_gains_p = std::ptr::null_mut();
    }
    if let Some(coefs) = coefs {
        out_coefs.assign(&coefs.to_array_view().unwrap());
    } else {
        *out_coefs_p = std::ptr::null_mut();
    }
    lsnr
}


#[repr(C)]
pub struct DynArray {
    array: *mut c_uint,
    length: c_uint,
}


pub unsafe extern "C" fn df_coef_size(st: *const DFState) -> DynArray {
    let state = st.as_ref().expect("Invalid pointer");
    let mut shape = vec![
        state.m.ch as u32,
        state.m.df_order as u32,
        state.m.n_freqs as u32,
        2,
    ];
    let ret = DynArray {
        array: shape.as_mut_ptr(),
        length: shape.len() as u32,
    };
    std::mem::forget(shape);
    ret
}

pub unsafe extern "C" fn df_gain_size(st: *const DFState) -> DynArray {
    let state = st.as_ref().expect("Invalid pointer");
    let mut shape = vec![state.m.ch as u32, state.m.nb_erb as u32];
    let ret = DynArray {
        array: shape.as_mut_ptr(),
        length: shape.len() as u32,
    };
    std::mem::forget(shape);
    ret
}


#[no_mangle]
pub unsafe extern "C" fn df_free(model: *mut DFState) {
    let _ = Box::from_raw(model);
}
