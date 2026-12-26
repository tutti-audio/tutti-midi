//! The backend: the client of this crate over the page's `MIDIAccess`.

use std::cell::RefCell;
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use js_sys::Promise;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Event, MidiAccess, MidiPortDeviceState};

use super::access::request;
use super::input::open_input;
use super::listing::list_ports;
use super::open_ports::OpenPorts;
use super::output::open_output;
use crate::custom::{ClientInterface, Context, InputHandle, OpenInput, OpenOutput, OutputHandle};
use crate::port_ids::PortIds;
use crate::{Capabilities, Error, PortDirection};

/// The Web MIDI backend. It is neither `Send` nor `Sync`: it lives on the page's thread.
pub(crate) struct WebMidi {
    state: Rc<State>,
}

impl fmt::Debug for WebMidi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebMidi").finish_non_exhaustive()
    }
}

/// What the backend and its callbacks share.
struct State {
    context: Context,
    ids: RefCell<PortIds<(PortDirection, String)>>,
    /// How many handles are open on each input.
    open: Rc<RefCell<OpenPorts<Promise>>>,
    /// The access, once the browser gave it, and the listener that has the ports listed again.
    live: RefCell<Option<Live>>,
}

struct Live {
    access: MidiAccess,
    statechange: Closure<dyn FnMut(Event)>,
}

impl State {
    /// The browser gave `access`: it is listened to for changes, and the ports are listed, which is
    /// the first listing.
    fn accept_access(self: &Rc<Self>, access: MidiAccess) {
        // A client that closed while the browser asked the user has no use for it.
        if self.context.is_closed() {
            return;
        }
        let state = Rc::downgrade(self);
        let statechange = Closure::<dyn FnMut(Event)>::new(move |_: Event| {
            if let Some(state) = Weak::upgrade(&state) {
                state.relist();
            }
        });
        access.set_onstatechange(Some(statechange.as_ref().unchecked_ref()));
        *self.live.borrow_mut() = Some(Live {
            access,
            statechange,
        });
        self.relist();
    }

    /// Lists the connected ports again.
    fn relist(&self) {
        let access = self.live.borrow().as_ref().map(|live| live.access.clone());
        let Some(access) = access else {
            return;
        };
        self.context
            .list_with(|| list_ports(&access, &mut self.ids.borrow_mut()));
    }

    /// The access, if the browser gave it and the client is open.
    fn access(&self) -> Result<MidiAccess, Error> {
        self.live
            .borrow()
            .as_ref()
            .map(|live| live.access.clone())
            .ok_or(Error::NotReady)
    }
}

impl ClientInterface for WebMidi {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        let OpenInput { port, sink } = request;
        let access = self.state.access()?;
        let key = self.state.ids.borrow().key_of(port.id).cloned();
        let Some((PortDirection::Input, id)) = key else {
            return Err(Error::NotFound(port.id));
        };
        let input = access
            .inputs()
            .get(&id)
            .filter(|input| input.state() == MidiPortDeviceState::Connected)
            .ok_or(Error::NotFound(port.id))?;
        open_input(input, Rc::clone(&self.state.open), sink).map(Into::into)
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        let OpenOutput { port, sink } = request;
        let access = self.state.access()?;
        let key = self.state.ids.borrow().key_of(port.id).cloned();
        let Some((PortDirection::Output, id)) = key else {
            return Err(Error::NotFound(port.id));
        };
        let output = access
            .outputs()
            .get(&id)
            .filter(|output| output.state() == MidiPortDeviceState::Connected)
            .ok_or(Error::NotFound(port.id))?;
        Ok(open_output(output, &self.state.context, sink).into())
    }

    /// Web MIDI carries MIDI 1.0 bytes and publishes no endpoint: the one thing it answers is
    /// whether the access was given with System Exclusive messages.
    fn capabilities(&self) -> Capabilities {
        let sysex = self
            .state
            .live
            .borrow()
            .as_ref()
            .is_some_and(|live| live.access.sysex_enabled());
        Capabilities::new().with_sysex(sysex).with_byte_stream(true)
    }

    /// Takes the listener off the access. There is no thread to end.
    fn close(&self) -> Result<(), Error> {
        let live = self.state.live.borrow_mut().take();
        if let Some(live) = live {
            live.access.set_onstatechange(None);
            drop(live.statechange);
        }
        Ok(())
    }
}

impl Drop for WebMidi {
    fn drop(&mut self) {
        let _ = ClientInterface::close(self);
    }
}

/// Opens the backend. It returns at once: the browser's answer comes through the page's event loop,
/// and the first listing, which is [`Event::Ready`](crate::Event::Ready), follows it.
///
/// # Errors
///
/// None: a refusal of the browser ends the client with the error.
pub(crate) fn open(context: Context) -> Result<Arc<dyn ClientInterface>, Error> {
    let sysex = context.settings().sysex;
    let state = Rc::new(State {
        context,
        ids: RefCell::new(PortIds::new()),
        open: Rc::new(RefCell::new(OpenPorts::default())),
        live: RefCell::new(None),
    });
    let pending = Rc::clone(&state);
    spawn_local(async move {
        match request(sysex).await {
            Ok(access) => pending.accept_access(access),
            Err(error) => pending.context.fail(error),
        }
    });
    Ok(Arc::new(WebMidi { state }))
}
