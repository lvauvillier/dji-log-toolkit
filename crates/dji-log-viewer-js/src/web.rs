//! The glue with the page: the viewer runs in eframe's web runner, in the page's canvas. A call
//! of the page goes to an inbox that the viewer reads at its next frame; its events go out after
//! the frame, so that a listener may call the viewer again.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use dji_log_viewer::{Features, Viewer as Inner};
use flight_import::dji::{Keychains, KeychainsRequest};
use flight_import::{BoxFuture, DjiApi, KeychainError, KeychainProvider};
use flight_session::{Call, CommandError, Session, Source};
use js_sys::{Function, Object, Promise, Reflect, Uint8Array};
use serde::Serialize;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::events::page_event;
use crate::options::PageOptions;

#[wasm_bindgen(typescript_custom_section)]
const TYPESCRIPT: &'static str = crate::TYPESCRIPT;

/// A promise's two ends
struct Settle {
    resolve: Function,
    reject: Function,
}

/// What the page and the viewer share
#[derive(Default)]
struct Shared {
    /// Calls of the page, for the next frame
    inbox: Vec<(Call, Settle)>,
    /// Calls whose work runs, by command id, the oldest first
    pending: HashMap<String, VecDeque<Settle>>,
    listeners: Vec<(u32, String, Function)>,
    next_listener: u32,
    ctx: Option<egui::Context>,
}

impl Shared {
    fn repaint(&self) {
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }
}

/// The app eframe runs: the viewer, which draws everything
struct Host {
    viewer: Inner,
    shared: Rc<RefCell<Shared>>,
}

impl eframe::App for Host {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.viewer.begin_frame(ctx);
        let inbox = std::mem::take(&mut self.shared.borrow_mut().inbox);
        for (call, settle) in inbox {
            self.run(call, settle);
        }
        self.viewer.logic(ctx);
        let mut out = Vec::new();
        for event in self.viewer.events() {
            if let dji_log_viewer::Event::Finished { id, result } = &event {
                let settle = self
                    .shared
                    .borrow_mut()
                    .pending
                    .get_mut(id)
                    .and_then(VecDeque::pop_front);
                if let Some(settle) = settle {
                    settle_with(&settle, result.clone());
                }
            }
            out.extend(page_event(&event));
        }
        if out.is_empty() {
            return;
        }
        // After the frame: a listener may call the viewer
        let shared = Rc::clone(&self.shared);
        wasm_bindgen_futures::spawn_local(async move {
            for (name, value) in out {
                let listeners: Vec<Function> = shared
                    .borrow()
                    .listeners
                    .iter()
                    .filter(|(_, event, _)| event == name || event == "*")
                    .map(|(_, _, listener)| listener.clone())
                    .collect();
                let mut value = value;
                if let Value::Object(fields) = &mut value {
                    fields.insert("type".into(), json!(name));
                }
                let value = to_js(&value);
                for listener in listeners {
                    let _ = listener.call1(&JsValue::NULL, &value);
                }
            }
        });
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.viewer.ui(ui);
    }

    /// For the page's calls between frames
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

impl Host {
    /// Runs a call of the page: settled now, or once its work is done
    fn run(&mut self, call: Call, settle: Settle) {
        let id = call.id.clone();
        match self.viewer.execute(call) {
            Some(result) => settle_with(&settle, result),
            None => self
                .shared
                .borrow_mut()
                .pending
                .entry(id)
                .or_default()
                .push_back(settle),
        }
    }
}

fn to_js<T: Serialize + ?Sized>(value: &T) -> JsValue {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .unwrap_or(JsValue::NULL)
}

/// An `Error` with the command's code and fix
fn js_error(error: &CommandError) -> JsValue {
    let js = js_sys::Error::new(&error.message);
    let _ = Reflect::set(&js, &"code".into(), &to_js(&error.code));
    if let Some(fix) = &error.fix {
        let _ = Reflect::set(&js, &"fix".into(), &fix.into());
    }
    js.into()
}

fn settle_with(settle: &Settle, result: Result<Value, CommandError>) {
    let _ = match result {
        Ok(value) => settle.resolve.call1(&JsValue::NULL, &to_js(&value)),
        Err(error) => settle.reject.call1(&JsValue::NULL, &js_error(&error)),
    };
}

/// The keychains from the page's `fetchKeychains`
struct PageKeychains(Function);

impl KeychainProvider for PageKeychains {
    fn fetch<'a>(
        &'a self,
        requests: &'a [KeychainsRequest],
    ) -> BoxFuture<'a, Result<Keychains, KeychainError>> {
        Box::pin(async move {
            let mut last = KeychainError::NoKey;
            for request in requests {
                let answer = match self.0.call1(&JsValue::NULL, &to_js(request)) {
                    Ok(answer) => JsFuture::from(Promise::resolve(&answer)).await,
                    Err(error) => Err(error),
                };
                match answer.map(serde_wasm_bindgen::from_value::<Keychains>) {
                    Ok(Ok(keychains)) => return Ok(keychains),
                    Ok(Err(error)) => last = KeychainError::Api(error.to_string()),
                    Err(error) => {
                        last = KeychainError::Api(
                            error
                                .as_string()
                                .or_else(|| {
                                    error.dyn_ref::<js_sys::Error>().map(|e| e.message().into())
                                })
                                .unwrap_or_else(|| "fetchKeychains failed".into()),
                        )
                    }
                }
            }
            Err(last)
        })
    }
}

/// A viewer in a canvas of the page
#[wasm_bindgen(skip_typescript)]
pub struct Viewer {
    runner: eframe::WebRunner,
    shared: Rc<RefCell<Shared>>,
}

/// Starts a viewer in `canvas`: resolves once it draws
#[wasm_bindgen(js_name = createViewer, skip_typescript)]
pub async fn create_viewer(
    canvas: web_sys::HtmlCanvasElement,
    options: JsValue,
) -> Result<Viewer, JsError> {
    // The callback apart, the rest is JSON
    let (json, fetch) = if options.is_undefined() || options.is_null() {
        (json!({}), None)
    } else {
        let copy = Object::assign(&Object::new(), &options.into());
        let fetch = Reflect::get(&copy, &"fetchKeychains".into())
            .ok()
            .and_then(|f| f.dyn_into::<Function>().ok());
        let _ = Reflect::delete_property(&copy, &"fetchKeychains".into());
        let json: Value = serde_wasm_bindgen::from_value(copy.into())
            .map_err(|error| JsError::new(&format!("invalid options: {error}")))?;
        (json, fetch)
    };
    let page = PageOptions::from_json(json).map_err(|error| JsError::new(&error))?;
    let options = page.viewer().map_err(|error| JsError::new(&error))?;
    let mut session = Session::new();
    if let Some(fetch) = fetch {
        session.set_keychains(Arc::new(PageKeychains(fetch)));
    } else if let Some(api) = &page.dji_api {
        let mut dji = DjiApi::new(&api.api_key);
        if let Some(endpoint) = &api.endpoint {
            dji = dji.with_endpoint(endpoint);
        }
        session.set_keychains(Arc::new(dji));
    }
    let shared = Rc::new(RefCell::new(Shared::default()));
    let runner = eframe::WebRunner::new();
    let app_shared = Rc::clone(&shared);
    runner
        .start(
            canvas,
            eframe::WebOptions::default(),
            Box::new(move |cc| {
                dji_log_viewer::install_map_renderer(cc.wgpu_render_state.as_ref());
                app_shared.borrow_mut().ctx = Some(cc.egui_ctx.clone());
                Ok(Box::new(Host {
                    viewer: Inner::new(&cc.egui_ctx, session, options),
                    shared: app_shared,
                }))
            }),
        )
        .await
        .map_err(|error| JsError::new(&format!("the viewer couldn't start: {error:?}")))?;
    Ok(Viewer { runner, shared })
}

#[wasm_bindgen]
impl Viewer {
    /// Runs a command: its result, or an error with its code and fix
    pub fn execute(&self, id: String, params: JsValue, file: JsValue) -> Promise {
        let shared = Rc::clone(&self.shared);
        let runner = &self.runner;
        Promise::new(&mut |resolve, reject| {
            let settle = Settle { resolve, reject };
            let call = match call(&id, &params, &file) {
                Ok(call) => call,
                Err(message) => {
                    let error =
                        CommandError::new(flight_session::ErrorCode::InvalidParams, message);
                    settle_with(&settle, Err(error));
                    return;
                }
            };
            // At once between frames, which a hidden page may not draw; else at the next frame
            if let Some(mut host) = runner.app_mut::<Host>() {
                host.run(call, settle);
            } else {
                shared.borrow_mut().inbox.push((call, settle));
            }
            shared.borrow().repaint();
        })
    }

    /// Opens a log; its keychains, if the host has them, spare the fetch
    pub fn open(&self, name: String, bytes: Uint8Array, keychains: JsValue) -> Promise {
        let params = Object::new();
        if !keychains.is_undefined() {
            let _ = Reflect::set(&params, &"keychains".into(), &keychains);
        }
        let file = Object::new();
        let _ = Reflect::set(&file, &"name".into(), &name.into());
        let _ = Reflect::set(&file, &"bytes".into(), &bytes);
        self.execute("flight_open".into(), params.into(), file.into())
    }

    /// Calls `listener` on each event of that name, or on every one with "*"; gives the
    /// function that stops it
    pub fn on(&self, event: String, listener: Function) -> Result<JsValue, JsError> {
        if !crate::events::NAMES.contains(&event.as_str()) {
            return Err(JsError::new(&format!("no event `{event}`")));
        }
        let id = {
            let mut shared = self.shared.borrow_mut();
            let id = shared.next_listener;
            shared.next_listener += 1;
            shared.listeners.push((id, event, listener));
            id
        };
        let shared = Rc::downgrade(&self.shared);
        let off = Closure::<dyn FnMut()>::new(move || {
            if let Some(shared) = shared.upgrade() {
                shared
                    .borrow_mut()
                    .listeners
                    .retain(|(other, _, _)| *other != id);
            }
        });
        Ok(off.into_js_value())
    }

    /// What to keep for next time, to give back in the options
    pub fn state(&self) -> Result<JsValue, JsError> {
        let host = self
            .runner
            .app_mut::<Host>()
            .ok_or_else(|| JsError::new("the viewer is drawing, or was destroyed"))?;
        // Through serde_json, which writes the tiles' numeric keys as text
        let state = serde_json::to_value(host.viewer.state())
            .map_err(|error| JsError::new(&format!("the state couldn't be written: {error}")))?;
        Ok(to_js(&state))
    }

    /// Every command a host can run
    pub fn commands(&self) -> JsValue {
        let specs: Vec<Value> = dji_log_viewer::commands::commands()
            .map(|spec| {
                json!({
                    "id": spec.id,
                    "title": spec.title,
                    "summary": spec.summary,
                    "params": (spec.params)(),
                    "readOnly": spec.effects.is_read_only(),
                    "requiresFlight": spec.requires == flight_session::Requires::OpenFlight,
                })
            })
            .collect();
        to_js(&specs)
    }

    /// Switches features off, the others on
    #[wasm_bindgen(js_name = setDisabledFeatures)]
    pub fn set_disabled_features(&self, features: JsValue) -> Result<(), JsError> {
        let disabled: Vec<dji_log_viewer::Feature> = serde_wasm_bindgen::from_value(features)
            .map_err(|error| JsError::new(&format!("not features: {error}")))?;
        let mut host = self
            .runner
            .app_mut::<Host>()
            .ok_or_else(|| JsError::new("the viewer is drawing, or was destroyed"))?;
        host.viewer.set_features(Features::without(disabled));
        self.shared.borrow().repaint();
        Ok(())
    }

    /// Frees the canvas, the GPU's resources and the listeners; the calls still running fail
    pub fn destroy(&self) {
        self.runner.destroy();
        let mut shared = self.shared.borrow_mut();
        shared.listeners.clear();
        let destroyed = CommandError::new(
            flight_session::ErrorCode::Unavailable,
            "the viewer was destroyed",
        );
        for (_, settle) in shared.inbox.drain(..) {
            settle_with(&settle, Err(destroyed.clone()));
        }
        for (_, queue) in shared.pending.drain() {
            for settle in queue {
                settle_with(&settle, Err(destroyed.clone()));
            }
        }
        shared.ctx = None;
    }
}

/// A call from what the page gave
fn call(id: &str, params: &JsValue, file: &JsValue) -> Result<Call, String> {
    let params: Value = if params.is_undefined() || params.is_null() {
        json!({})
    } else {
        serde_wasm_bindgen::from_value(params.clone())
            .map_err(|error| format!("params: {error}"))?
    };
    let mut call = Call::new(id, params);
    if !file.is_undefined() && !file.is_null() {
        let name = Reflect::get(file, &"name".into())
            .ok()
            .and_then(|name| name.as_string())
            .ok_or("the file has no `name`")?;
        let bytes = Reflect::get(file, &"bytes".into())
            .ok()
            .and_then(|bytes| bytes.dyn_into::<Uint8Array>().ok())
            .ok_or("the file's `bytes` must be a Uint8Array")?;
        call = call.with_source(Source {
            name,
            bytes: bytes.to_vec(),
        });
    }
    Ok(call)
}
