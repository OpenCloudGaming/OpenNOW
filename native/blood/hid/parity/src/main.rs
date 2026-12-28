//! Runs a script of HID operations against the Rust crate and prints what each one answered.
//! `../parity.blood` runs the same script against the Blood package.
use opennow_streamer_hid::descriptor::{DescriptorError, ReportDescriptor};
use opennow_streamer_hid::generic::*;
use opennow_streamer_hid::session::HidSessionError;
use opennow_streamer_hid::*;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

struct Args<'a>(std::str::Split<'a, char>);

impl Args<'_> {
    fn int(&mut self) -> u64 {
        self.0.next().unwrap().parse().unwrap()
    }
    fn axis(&mut self) -> i16 {
        self.int() as u16 as i16
    }
    fn bytes(&mut self) -> Vec<u8> {
        let text = self.0.next().unwrap();
        (0..text.len() / 2)
            .map(|at| u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).unwrap())
            .collect()
    }
    fn snapshot(&mut self) -> SonySnapshot {
        SonySnapshot {
            slot: self.int() as u8,
            incarnation: self.int(),
            buttons: self.int() as u16,
            left_trigger: self.int() as u8,
            right_trigger: self.int() as u8,
            left_stick_x: self.axis(),
            left_stick_y: self.axis(),
            right_stick_x: self.axis(),
            right_stick_y: self.axis(),
            touchpad_click: self.int() != 0,
            contacts: [(); 2].map(|_| SonyContact {
                active: self.int() != 0,
                x: self.axis(),
                y: self.axis(),
            }),
            observed_at_us: self.int(),
        }
    }
    fn claims(&mut self) -> Vec<Option<SdlDeviceClaim>> {
        (0..self.int())
            .map(|_| {
                (self.int() != 0).then(|| SdlDeviceClaim {
                    slot: self.int() as u8,
                    incarnation: self.int(),
                    vendor: self.int() as u16,
                    product: self.int() as u16,
                })
            })
            .collect()
    }
    fn devices(&mut self) -> Vec<GenericDevice> {
        (0..self.int())
            .map(|_| GenericDevice {
                slot: self.int() as u8,
                incarnation: self.int(),
                vendor: self.int() as u16,
                product: self.int() as u16,
                revision: self.int() as u16,
                interfaces: (0..self.int())
                    .map(|_| GenericInterface {
                        number: self.int() as u8,
                        descriptor: self.bytes(),
                    })
                    .collect(),
            })
            .collect()
    }
    fn report(&mut self) -> GenericReport {
        GenericReport {
            slot: self.int() as u8,
            incarnation: self.int(),
            interface: self.int() as u8,
            operation: self.int() as u8,
            error: self.int() != 0,
            bytes: self.bytes(),
        }
    }
}

fn option(value: Option<u64>) -> String {
    value.map_or("-".to_owned(), |value| value.to_string())
}

fn checked(value: Result<(), GenericError>) -> String {
    value.map_or_else(|error| error.to_string(), |()| "ok".to_owned())
}

fn described(value: Result<Vec<u8>, DescriptorError>) -> String {
    value.map_or_else(|error| error.to_string(), |bytes| hex(&bytes))
}

fn hid_out(entries: Vec<HidOutbound>) -> String {
    let mut out = String::new();
    for entry in entries {
        out += &match entry {
            HidOutbound::Attach { low_id } => format!("attach {low_id};"),
            HidOutbound::Report { low_id, bytes } => format!("report {low_id} {};", hex(&bytes[..])),
            HidOutbound::Release { low_id, bytes } => format!("release {low_id} {};", hex(&bytes[..])),
            HidOutbound::Removal { low_id } => format!("removal {low_id};"),
        };
    }
    out
}

fn generic_out(entry: &GenericOutbound) -> String {
    match entry {
        GenericOutbound::Attach { request_id, device } => format!("attach {request_id} {} {};", device.slot, device.incarnation),
        GenericOutbound::Detach { device_id } => format!("detach {device_id};"),
        GenericOutbound::Report { device_id, interface, operation, error, bytes, slot, incarnation, release } => {
            format!("report {device_id} {interface} {operation} {error} {} {slot} {incarnation} {release};", hex(bytes))
        }
    }
}

fn output(value: Option<GenericOutput>) -> String {
    value.map_or("-".to_owned(), |o| format!("{} {} {} {} {}", o.slot, o.incarnation, o.interface, o.operation, hex(&o.bytes)))
}

fn built(value: Option<(u8, [u8; 64])>) -> String {
    value.map_or("-".to_owned(), |(id, bytes)| format!("{id} {}", hex(&bytes)))
}

struct World {
    runtime: HidRuntime,
    endpoints: Vec<EndpointToken>,
    session: HidSession,
    generic: GenericSession,
    outgoing: Vec<GenericOutbound>,
}

impl World {
    fn new(mask: u32) -> Self {
        Self {
            runtime: HidRuntime::new(),
            endpoints: Vec::new(),
            session: HidSession::new(SonyCapability { server_mask: mask, ..SonyCapability::default() }),
            generic: GenericSession::new(1),
            outgoing: Vec::new(),
        }
    }

    fn queue(&mut self, entries: Vec<GenericOutbound>) -> String {
        let text = entries.iter().map(generic_out).collect();
        self.outgoing.extend(entries);
        text
    }

    fn run(&mut self, operation: &str, args: &mut Args) -> String {
        let runtime = &self.runtime;
        match operation {
            "descriptor" => match ReportDescriptor::parse(&args.bytes()) {
                Err(error) => error.to_string(),
                Ok(parsed) => {
                    let report = args.bytes();
                    let id = parsed.report_id(&report).map_or_else(|error| error.to_string(), |id| id.to_string());
                    format!("{id} {}", described(parsed.release(&report)))
                }
            },
            "touch" => ds4::normalize_touch_axis(f32::from_bits(args.int() as u32)).to_string(),
            "new" => {
                *self = Self::new(args.int() as u32);
                String::new()
            }
            "inventory" => {
                let update = runtime.replace_inventory(&args.claims());
                format!("{:?} {}", update.outcome, update.epoch)
            }
            "open" => {
                let token = runtime.open_endpoint();
                self.endpoints.push(token);
                String::new()
            }
            "close" => {
                let at = args.int() as usize;
                if let Some(token) = self.endpoints.get(at) {
                    runtime.close_endpoint(*token);
                }
                String::new()
            }
            "bind" => option(runtime.bind_session(args.int()).map(|binding| binding.generation)),
            "unbind" => {
                runtime.unbind_session(args.int());
                String::new()
            }
            "admit" => {
                let mask = args.int() as u16;
                runtime.set_session_admission(mask, runtime.inventory_epoch() + args.int()).to_string()
            }
            "active" => {
                runtime.set_active(args.int() != 0);
                String::new()
            }
            "submit" => {
                let mut ordinary = String::new();
                let admission = runtime.submit_snapshot_with(args.snapshot(), |snapshot, bitmap| ordinary = format!(" {} {bitmap}", snapshot.slot));
                format!("{admission:?}{ordinary}")
            }
            "drain" => {
                let mut out = String::new();
                for item in runtime.drain(args.int() as usize) {
                    out += &match item {
                        IngressItem::Snapshot(s) => format!("snapshot {} {} {};", s.slot, s.incarnation, s.observed_at_us),
                        IngressItem::Release { slot, incarnation, observed_at_us } => format!("release {slot} {incarnation} {observed_at_us};"),
                        IngressItem::Fault { slot, incarnation, observed_at_us } => format!("fault {slot} {incarnation} {observed_at_us};"),
                    };
                }
                out
            }
            "state" => {
                let mut out = format!(
                    "{} {} {} {} {}", option(runtime.session_generation()), runtime.is_active(),
                    runtime.pending_states(), runtime.dropped_states(), runtime.faulted_sources()
                );
                for slot in 0..5 {
                    let mode = match runtime.source_mode(slot) {
                        Some(SourceMode::Rich) => "rich",
                        Some(SourceMode::OrdinaryFallback) => "ordinary",
                        None => "-",
                    };
                    out += &format!(" {mode} {} {}", runtime.output_admitted(slot), option(self.session.attached(slot)));
                }
                format!("{out} {} {}", self.session.rich_slot_mask(), runtime.inventory().rich_slot_mask())
            }
            "session-reconcile" => hid_out(self.session.reconcile(&self.runtime.inventory())),
            "session-adopt" => args.claims().into_iter().flatten().map(|claim| match self.session.adopt(claim) {
                Ok(HidAttachment::Attached) => "attached;",
                Ok(HidAttachment::Refused) => "refused;",
                Ok(HidAttachment::Removed) => "removed;",
                Err(HidSessionError::UnsupportedIdentity) => "unsupported;",
            }).collect(),
            "session-retire" => hid_out(self.session.retire(args.int() as u8)),
            "session-build" => built(self.session.build_report(&args.snapshot())),
            "session-release" => built(self.session.release_snapshot(args.int() as u8)),
            "session-output" => {
                let low_id = args.int() as u8;
                self.session.take_output(&args.bytes(), low_id).map_or("-".to_owned(), |r| {
                    format!("{} {} {} {}", r.slot, r.incarnation, r.low_frequency, r.high_frequency)
                })
            }
            "generic-inventory" => checked(runtime.generic.replace_inventory(args.devices())),
            "generic-submit" => checked(runtime.generic.submit_report(args.report())),
            "generic-push" => {
                let r = args.report();
                checked(runtime.generic.push_output(GenericOutput {
                    slot: r.slot, incarnation: r.incarnation, interface: r.interface, operation: r.operation, bytes: r.bytes,
                }))
            }
            "generic-take" => output(runtime.generic.take_output()),
            "generic-drain" => {
                let mut out = String::new();
                for item in runtime.generic.drain(args.int() as usize) {
                    out += &match item {
                        GenericIngress::Report(r) => {
                            let line = format!("report {} {} {};", r.slot, r.incarnation, hex(&r.bytes));
                            if let Some(entry) = self.generic.report(r) {
                                self.outgoing.push(entry);
                            }
                            line
                        }
                        GenericIngress::Release { slot, incarnation } => format!("release {slot} {incarnation};"),
                        GenericIngress::Fault { slot, incarnation } => format!("fault {slot} {incarnation};"),
                    };
                }
                out
            }
            "generic-reconcile" => {
                let entries = self.generic.reconcile(&runtime.generic.inventory_snapshot().0, runtime.generic.capture_state().0);
                self.queue(entries)
            }
            "generic-capture" => {
                let entries = self.generic.set_capture(args.int() != 0);
                self.queue(entries)
            }
            "generic-fault" => {
                let slot = args.int() as u8;
                let entries = self.generic.fault(slot, args.int());
                self.queue(entries)
            }
            "generic-sent" => {
                let count = (args.int() as usize).min(self.outgoing.len());
                for entry in self.outgoing.drain(..count) {
                    self.generic.sent(&entry);
                }
                count.to_string()
            }
            "generic-response" => {
                let (request, control) = (args.int() as u8, args.int() as u8);
                self.generic.handle_response(request, control, 0, args.int() as u8);
                String::new()
            }
            "generic-output" => {
                let (device, interface, operation) = (args.int() as u8, args.int() as u8, args.int() as u8);
                output(self.generic.output(device, interface, operation, &args.bytes()))
            }
            "generic-state" => {
                runtime.generic.publish_admissions(&self.generic);
                let (capture, epoch) = runtime.generic.capture_state();
                let mut out = format!("{capture} {epoch} {}", runtime.generic.inventory_snapshot().1);
                for row in runtime.generic.admissions_snapshot() {
                    out += &format!(" {} {} {:?}", row.slot, row.incarnation, row.admission);
                }
                out
            }
            _ => panic!("unknown operation {operation}"),
        }
    }
}

fn main() {
    let input = std::io::read_to_string(std::io::stdin()).unwrap();
    let mut world = World::new(5);
    let mut out = String::new();
    for line in input.lines() {
        let mut args = Args(line.split(' '));
        let operation = args.0.next().unwrap();
        out += &world.run(operation, &mut args);
        out.push('\n');
    }
    print!("{out}");
}
