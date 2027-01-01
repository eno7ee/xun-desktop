use crate::ui::{
    Typography, destructive_color, divider_color, manual_field, mono_family, radius_tile,
    settings_select,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use xrz_model::{Flow, Network, Node, RealitySettings, Security, TlsSettings, TransportSettings};

#[derive(Clone, Copy)]
pub(super) struct ManualForm {
    submitted: Signal<bool>,
    name: Signal<String>,
    address: Signal<String>,
    port: Signal<String>,
    uuid: Signal<String>,
    network: Signal<&'static str>,
    path: Signal<String>,
    host: Signal<String>,
    flow: Signal<&'static str>,
    reality: Signal<&'static str>,
    sni: Signal<String>,
    pbk: Signal<String>,
    sid: Signal<String>,
    fingerprint: Signal<String>,
}

pub(super) const NETWORKS: &[&str] = &["TCP", "WS", "HTTPUpgrade", "XHTTP"];
const FLOWS: &[&str] = &["无", "Vision", "Vision-udp443"];
const SECURITIES: &[&str] = &["无加密", "TLS", "REALITY"];
const ADDRESS_REQUIRED: &str = "地址不能为空";
const PORT_ZERO: &str = "端口不能为 0：请填写服务器的实际端口";
const PORT_INVALID: &str = "端口需为 1–65535 的数字";

type CheckedField<T> = Result<T, &'static str>;

fn is_uuid_shape(text: &str) -> bool {
    if text.len() == 32 {
        return text.bytes().all(|c| c.is_ascii_hexdigit());
    }
    text.len() == 36
        && text.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

#[derive(PartialEq, Eq)]
pub(super) struct ManualSnapshot {
    name: String,
    address: String,
    port: String,
    uuid: String,
    network: &'static str,
    path: String,
    host: String,
    flow: &'static str,
    reality: &'static str,
    sni: String,
    pbk: String,
    sid: String,
    fingerprint: String,
}

impl ManualForm {
    pub(super) fn new() -> Self {
        let form = Self {
            submitted: signal(false),
            name: signal(String::new()),
            address: signal(String::new()),
            port: signal(String::new()),
            uuid: signal(String::new()),
            network: signal(""),
            path: signal(String::new()),
            host: signal(String::new()),
            flow: signal(""),
            reality: signal(""),
            sni: signal(String::new()),
            pbk: signal(String::new()),
            sid: signal(String::new()),
            fingerprint: signal(String::new()),
        };
        form.reset();
        form
    }

    pub(super) fn track_changes(&self) {
        self.name.with(|_| ());
        self.address.with(|_| ());
        self.port.with(|_| ());
        self.uuid.with(|_| ());
        self.network.with(|_| ());
        self.path.with(|_| ());
        self.host.with(|_| ());
        self.flow.with(|_| ());
        self.reality.with(|_| ());
        self.sni.with(|_| ());
        self.pbk.with(|_| ());
        self.sid.with(|_| ());
        self.fingerprint.with(|_| ());
    }

    pub(super) fn restart_validation(&self) {
        self.submitted.set(false);
    }

    pub(super) fn reset(&self) {
        self.restart_validation();
        self.name.set(String::new());
        self.address.set(String::new());
        self.port.set(String::new());
        self.uuid.set(String::new());
        self.network.set("TCP");
        self.path.set(String::new());
        self.host.set(String::new());
        self.flow.set("无");
        self.reality.set("无加密");
        self.sni.set(String::new());
        self.pbk.set(String::new());
        self.sid.set(String::new());
        self.fingerprint.set("chrome".to_owned());
    }

    pub(super) fn snapshot(&self) -> ManualSnapshot {
        ManualSnapshot {
            name: self.name.get_untracked(),
            address: self.address.get_untracked(),
            port: self.port.get_untracked(),
            uuid: self.uuid.get_untracked(),
            network: self.network.get_untracked(),
            path: self.path.get_untracked(),
            host: self.host.get_untracked(),
            flow: self.flow.get_untracked(),
            reality: self.reality.get_untracked(),
            sni: self.sni.get_untracked(),
            pbk: self.pbk.get_untracked(),
            sid: self.sid.get_untracked(),
            fingerprint: self.fingerprint.get_untracked(),
        }
    }

    pub(super) fn fill(&self, node: &Node) {
        self.restart_validation();
        self.name.set(node.name.clone());
        self.address.set(node.address.clone());
        self.port.set(node.port.to_string());
        self.uuid.set(node.uuid.clone());
        self.network.set(match node.network {
            Network::Ws => "WS",
            Network::HttpUpgrade => "HTTPUpgrade",
            Network::Xhttp => "XHTTP",
            Network::Tcp => "TCP",
        });
        let transport = node.transport.clone().unwrap_or_default();
        self.path.set(transport.path.unwrap_or_default());
        self.host.set(transport.host.unwrap_or_default());
        self.flow.set(match node.flow {
            Flow::Vision => "Vision",
            Flow::VisionUdp443 => "Vision-udp443",
            Flow::None => "无",
        });
        self.reality.set(crate::ui::security_label(&node.security));
        let reality = (node.security == Security::Reality)
            .then(|| node.reality.clone())
            .flatten();
        let tls = (node.security == Security::Tls)
            .then(|| node.tls.clone())
            .flatten();
        let (sni, pbk, sid, fingerprint) = match reality {
            Some(reality) => (
                reality.server_name.unwrap_or_default(),
                reality.public_key.unwrap_or_default(),
                reality.short_id.unwrap_or_default(),
                reality.fingerprint,
            ),
            None => (
                String::new(),
                String::new(),
                String::new(),
                "chrome".to_owned(),
            ),
        };
        self.sni.set(sni);
        self.pbk.set(pbk);
        self.sid.set(sid);
        self.fingerprint.set(fingerprint);
        if let Some(tls) = &tls {
            self.sni.set(tls.server_name.clone().unwrap_or_default());
        }
    }

    fn non_empty(signal: &Signal<String>) -> Option<String> {
        signal.with(|value| {
            let text = value.trim();
            (!text.is_empty()).then(|| text.to_owned())
        })
    }

    fn error<T: 'static>(self, check: fn(Self) -> CheckedField<T>) -> Memo<Option<String>> {
        computed(move || {
            if self.submitted.get() {
                check(self).err().map(str::to_owned)
            } else {
                None
            }
        })
    }

    fn address(self) -> CheckedField<String> {
        Self::non_empty(&self.address).ok_or(ADDRESS_REQUIRED)
    }

    fn uuid(self) -> CheckedField<String> {
        let uuid = Self::non_empty(&self.uuid).ok_or("UUID 不能为空")?;
        is_uuid_shape(&uuid)
            .then_some(uuid)
            .ok_or("UUID 格式不对：应为 8-4-4-4-12 的十六进制（连字符可有可无）")
    }

    fn port(self) -> CheckedField<u16> {
        match self.port.with(|value| value.trim().parse()) {
            Ok(0) => Err(PORT_ZERO),
            Ok(port) => Ok(port),
            Err(_) => Err(PORT_INVALID),
        }
    }

    fn network(self) -> Network {
        match self.network.get() {
            "WS" => Network::Ws,
            "HTTPUpgrade" => Network::HttpUpgrade,
            "Xhttp" | "XHTTP" => Network::Xhttp,
            _ => Network::Tcp,
        }
    }

    fn flow(self) -> CheckedField<Flow> {
        let flow = match self.flow.get() {
            "Vision" => Flow::Vision,
            "Vision-udp443" => Flow::VisionUdp443,
            _ => Flow::None,
        };
        if flow != Flow::None && self.network() != Network::Tcp {
            return Err("vision flow 只能搭配 TCP 传输");
        }
        Ok(flow)
    }

    fn security(self) -> CheckedField<Security> {
        match self.reality.get() {
            "REALITY" if self.network() != Network::Tcp => {
                Err("REALITY 只能搭配 TCP 传输；ws/httpupgrade 等场景应使用 TLS")
            }
            "REALITY" => Ok(Security::Reality),
            "TLS" => Ok(Security::Tls),
            _ => Ok(Security::None),
        }
    }

    fn public_key(self) -> CheckedField<Option<String>> {
        if self.reality.get() == "REALITY" {
            return Self::non_empty(&self.pbk)
                .map(Some)
                .ok_or("REALITY 需要公钥 pbk");
        }
        Ok(None)
    }

    pub(super) fn submit(self, previous: Option<&Node>) -> CheckedField<Node> {
        self.submitted.set(true);
        let address = self.address()?;
        let uuid = self.uuid()?;
        let port = self.port()?;
        let network = self.network();
        let flow = self.flow()?;
        let security = self.security()?;
        let transport = (network != Network::Tcp).then(|| TransportSettings {
            path: Self::non_empty(&self.path),
            host: Self::non_empty(&self.host),
        });
        let (reality, tls) = match security {
            Security::Reality => {
                let original = previous.and_then(|node| node.reality.as_ref());
                let settings = RealitySettings {
                    public_key: self.public_key()?,
                    short_id: Self::non_empty(&self.sid),
                    server_name: Self::non_empty(&self.sni),
                    fingerprint: Self::non_empty(&self.fingerprint)
                        .unwrap_or_else(|| "chrome".to_owned()),
                    spider_x: original.and_then(|reality| reality.spider_x.clone()),
                    mldsa65_verify: original.and_then(|reality| reality.mldsa65_verify.clone()),
                    post_quantum: original.and_then(|reality| reality.post_quantum),
                    mldsa65_seed: original.and_then(|reality| reality.mldsa65_seed.clone()),
                };
                (Some(settings), None)
            }
            Security::Tls => {
                let original = previous.and_then(|node| node.tls.as_ref());
                let settings = TlsSettings {
                    server_name: Self::non_empty(&self.sni),
                    alpn: original.map(|tls| tls.alpn.clone()).unwrap_or_default(),
                    allow_insecure: original.and_then(|tls| tls.allow_insecure),
                };
                (None, Some(settings))
            }
            Security::None => (None, None),
        };

        let name = Self::non_empty(&self.name).unwrap_or_else(|| format!("{address}:{port}"));
        Ok(Node {
            id: previous
                .map(|node| node.id.clone())
                .unwrap_or_else(Node::new_id),
            name,
            address,
            port,
            uuid,
            flow,
            network,
            security,
            reality,
            tls,
            transport,
            note: previous.and_then(|node| node.note.clone()),
        })
    }
}

pub(super) fn manual_tab_body(
    form: ManualForm,
    edit_hint: Memo<Option<String>>,
) -> impl IntoElement {
    let address_error = form.error(ManualForm::address);
    let uuid_error = form.error(ManualForm::uuid);
    let port_error = form.error(ManualForm::port);
    let address_message = (ADDRESS_REQUIRED, element_ref());
    let port_messages = [PORT_INVALID, PORT_ZERO].map(|message| (message, element_ref()));
    let flow_error = form.error(ManualForm::flow);
    let security_error = form.error(ManualForm::security);
    let pbk_error = form.error(ManualForm::public_key);
    let height = signal(0.0);
    let constrained = move || form.reality.get() == "REALITY" && window().height.0 < 560.0;
    let row_gap = move || px(if constrained() { 4.0 } else { 6.0 });
    let reserve_hint = move || !constrained() && !form.submitted.get();
    let validation_height = move || {
        if constrained() {
            px(0.0)
        } else {
            px(crate::ui::COMPACT_CONTROL_HEIGHT + 4.0 + 16.0 * font_scale())
        }
    };
    scroll()
        .test_id("manual-form-scroll")
        .mx(px(-4.0))
        .h(move || {
            if constrained() {
                window().height
            } else {
                px(height.get())
            }
        })
        .flex_shrink(1.0)
        .min_h_0()
        .child(
            view()
                .test_id("manual-form-fields")
                .on_layout(move |frame: &Bounds<Points>| height.set(frame.size.height.0))
                .flex_col()
                .gap(row_gap)
                .px_1()
                .child(when(
                    move || edit_hint.get().is_some(),
                    move || {
                        text(move || edit_hint.get().unwrap_or_default())
                            .text_xs()
                            .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(form_row(
                    "地址",
                    view()
                        .flex_col()
                        .gap_1()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(view().flex_1().min_w_0().child(reserved_input(
                                    form.address,
                                    "m-address",
                                    "地址",
                                    "example.com",
                                    address_error,
                                    [address_message],
                                )))
                                .child(field_label("端口"))
                                .child(view().w(px(76.0)).flex_shrink_0().child(reserved_input(
                                    form.port,
                                    "m-port",
                                    "端口",
                                    "443",
                                    port_error,
                                    port_messages,
                                ))),
                        )
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(reserved_error(address_error, address_message))
                                .child(view().flex_1().min_w_0().grid().grid_cols(1).children(
                                    port_messages.map(|message| {
                                        reserved_error(port_error, message)
                                            .col_start(1)
                                            .row_start(1)
                                    }),
                                )),
                        ),
                ))
                .child(
                    field_row("UUID", form.uuid, "m-uuid", "用户 ID", uuid_error)
                        .min_h(validation_height),
                )
                .child(field_row(
                    "名称",
                    form.name,
                    "m-name",
                    "可选",
                    computed(|| None),
                ))
                .child(
                    form_row(
                        "配置",
                        view()
                            .test_id("manual-config-band")
                            .flex_row()
                            .items_start()
                            .rounded(move || px(radius_tile()))
                            .bg(|| theme().muted)
                            .child(view().flex_1().min_w_0().child(settings_select(
                                "传输",
                                "m-network",
                                NETWORKS,
                                form.network,
                                computed(|| None),
                            )))
                            .child(vertical_rule())
                            .child(
                                view()
                                    .flex_1()
                                    .min_w_0()
                                    .child(settings_select(
                                        "流控", "m-flow", FLOWS, form.flow, flow_error,
                                    ))
                                    .child(validation_space(reserve_hint, move || {
                                        form.flow().err()
                                    })),
                            )
                            .child(vertical_rule())
                            .child(
                                view()
                                    .flex_1()
                                    .min_w_0()
                                    .child(settings_select(
                                        "加密",
                                        "m-security",
                                        SECURITIES,
                                        form.reality,
                                        security_error,
                                    ))
                                    .child(validation_space(reserve_hint, move || {
                                        form.security().err()
                                    })),
                            ),
                    )
                    .my(move || px(if constrained() { 0.0 } else { 4.0 })),
                )
                .child(when(
                    move || form.network.get() != "TCP",
                    move || {
                        paired_fields(
                            "路径",
                            manual_input(form.path, "m-path", "路径", "/path", computed(|| None)),
                            "主机",
                            manual_input(form.host, "m-host", "主机", "Host 头", computed(|| None)),
                        )
                    },
                ))
                .child(when(
                    move || form.reality.get() != "无加密",
                    move || {
                        field_row(
                            "SNI",
                            form.sni,
                            "m-sni",
                            "www.microsoft.com",
                            computed(|| None),
                        )
                    },
                ))
                .child(when(
                    move || form.reality.get() == "REALITY",
                    move || {
                        view()
                            .flex_col()
                            .gap(row_gap)
                            .child(
                                field_row("公钥", form.pbk, "m-pbk", "REALITY 公钥", pbk_error)
                                    .min_h(validation_height),
                            )
                            .child(paired_fields(
                                "短 ID",
                                manual_input(form.sid, "m-sid", "短 ID", "可选", computed(|| None)),
                                "指纹",
                                manual_input(
                                    form.fingerprint,
                                    "m-fp",
                                    "指纹",
                                    "chrome",
                                    computed(|| None),
                                ),
                            ))
                    },
                )),
        )
}

fn validation_space(
    reserve: impl Fn() -> bool + 'static,
    message: impl Fn() -> Option<&'static str> + 'static,
) -> impl IntoElement {
    dynamic(move || {
        reserve().then(&message).flatten().map(|hint| {
            text(hint)
                .text_sm()
                .mt_1()
                .invisible()
                .accessibility_elements_hidden(true)
        })
    })
}

fn vertical_rule() -> impl IntoElement {
    view()
        .w(crate::ui::stroke_width)
        .mt_2()
        .h_4()
        .flex_shrink_0()
        .bg(divider_color)
}

fn field_label(label: &'static str) -> Text {
    text(label)
        .text_xs()
        .flex_shrink_0()
        .text_color(|| theme().muted_foreground)
}

fn form_row(label: &'static str, body: impl IntoElement) -> View {
    view()
        .element_ref(&reveal_on_focus())
        .flex_row()
        .items_start()
        .gap_3()
        .child(
            view()
                .w(px(56.0))
                .h_8()
                .flex_shrink_0()
                .justify_center()
                .child(field_label(label)),
        )
        .child(view().flex_1().min_w_0().child(body))
}

fn paired_fields(
    label: &'static str,
    field: nsh_ui::InputElement,
    trailing_label: &'static str,
    trailing: nsh_ui::InputElement,
) -> impl IntoElement {
    form_row(
        label,
        view()
            .flex_row()
            .items_center()
            .gap_3()
            .child(view().flex_1().min_w_0().child(field))
            .child(field_label(trailing_label))
            .child(view().flex_1().min_w_0().child(trailing)),
    )
}

pub(super) fn field_row(
    label: &'static str,
    value: Signal<String>,
    test_id: &'static str,
    placeholder: &'static str,
    error: Memo<Option<String>>,
) -> View {
    form_row(
        label,
        nsh_ui::field()
            .invalid(move || error.get().is_some())
            .gap_1()
            .child(manual_input(value, test_id, label, placeholder, error))
            .child(
                nsh_ui::field_error()
                    .mt_0()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(destructive_color())
                    .errors(move || error.get().into_iter().collect::<nsh_ui::FieldErrors>()),
            ),
    )
}

fn manual_input(
    value: Signal<String>,
    id: &'static str,
    label: &'static str,
    placeholder: &'static str,
    error: Memo<Option<String>>,
) -> nsh_ui::InputElement {
    manual_field(value, placeholder, label)
        .ui_hint()
        .when(id != "m-name", |input| input.font_family(mono_family))
        .border_color(move || {
            if error.get().is_some() {
                destructive_color()
            } else {
                theme().input
            }
        })
        .test_id(id)
        .invalid(move || error.get().is_some())
}

fn reserved_input<const N: usize>(
    value: Signal<String>,
    id: &'static str,
    label: &'static str,
    placeholder: &'static str,
    error: Memo<Option<String>>,
    messages: [(&'static str, ElementRef); N],
) -> impl IntoElement {
    dynamic(move || {
        let field = nsh_ui::foundation::field::provide(move || error.get().is_some(), || false);
        effect(move || {
            if let Some(message) = error.get()
                && let Some((_, node)) = messages.iter().find(|(text, _)| *text == message)
            {
                field.register_error(*node);
            }
        });
        manual_input(value, id, label, placeholder, error)
    })
}

fn reserved_error(
    error: Memo<Option<String>>,
    (message, node): (&'static str, ElementRef),
) -> Text {
    let hidden = computed(move || error.with(|current| current.as_deref() != Some(message)));
    text(message)
        .element_ref(&node)
        .text_xs()
        .text_color(destructive_color())
        .accessibility_elements_hidden(hidden)
        .style_when(hidden, |s| s.invisible())
}

fn reveal_on_focus() -> ElementRef {
    let row = element_ref();
    row.on_focus_in(move || {
        row.reveal(
            nsh_core::RevealOptions::default()
                .vertical(nsh_core::ScrollAlignment::Nearest)
                .animated(false),
        );
    });
    row
}
