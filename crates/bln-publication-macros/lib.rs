//! Syntax-only expansion. No filesystem, environment, template or registry I/O.
use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as Tokens};
use quote::{format_ident, quote, quote_spanned};
use syn::{
    Attribute, Data, DeriveInput, Expr, Fields, Ident, LitInt, LitStr, Path, Token, Type, braced,
    parenthesized,
    parse::{Parse, ParseStream},
    parse_macro_input,
    spanned::Spanned,
};

#[proc_macro_derive(Component, attributes(component))]
pub fn derive_component(input: TokenStream) -> TokenStream {
    derive(parse_macro_input!(input as DeriveInput))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
struct Slot {
    name: Ident,
    minimum: usize,
    maximum: usize,
}
struct Contract {
    key: Option<LitStr>,
    runtime: Path,
    slots: Vec<Slot>,
    channels: Vec<Ident>,
}
fn contract(attrs: &[Attribute]) -> syn::Result<Contract> {
    let mut c = Contract {
        key: None,
        runtime: syn::parse_quote!(::berlin_publication),
        slots: vec![],
        channels: vec![],
    };
    for attr in attrs.iter().filter(|a| a.path().is_ident("component")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("key") {
                c.key = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("runtime") {
                c.runtime = meta.value()?.parse()?;
            } else if meta.path.is_ident("channels") {
                meta.parse_nested_meta(|m| {
                    c.channels.push(
                        m.path
                            .get_ident()
                            .cloned()
                            .ok_or_else(|| m.error("expected html or text"))?,
                    );
                    Ok(())
                })?;
            } else if meta.path.is_ident("slot") {
                let mut name = None;
                let mut minimum = 0;
                let mut maximum = 10_000;
                meta.parse_nested_meta(|m| {
                    if m.path.is_ident("name") {
                        let s: LitStr = m.value()?.parse()?;
                        name = Some(s.parse::<Ident>()?);
                    } else if m.path.is_ident("required") {
                        minimum = 1;
                    } else if m.path.is_ident("minimum") {
                        minimum = m.value()?.parse::<LitInt>()?.base10_parse()?;
                    } else if m.path.is_ident("maximum") {
                        maximum = m.value()?.parse::<LitInt>()?.base10_parse()?;
                    } else {
                        return Err(m.error("unknown slot setting"));
                    }
                    Ok(())
                })?;
                c.slots.push(Slot {
                    name: name.ok_or_else(|| meta.error("slot requires name"))?,
                    minimum,
                    maximum,
                });
            } else {
                return Err(meta.error("unknown component setting"));
            }
            Ok(())
        })?;
    }
    if c.channels.is_empty() {
        return Err(syn::Error::new(
            Span::call_site(),
            "component requires explicit channels(html, text)",
        ));
    }
    Ok(c)
}
fn optional(ty: &Type) -> bool {
    matches!(ty,Type::Path(p) if p.path.segments.last().is_some_and(|s|s.ident=="Option"))
}
fn derive(input: DeriveInput) -> syn::Result<Tokens> {
    let contract = contract(&input.attrs)?;
    let key = contract
        .key
        .as_ref()
        .ok_or_else(|| syn::Error::new(input.span(), "component requires key"))?;
    validate_key(key)?;
    let fields = property_fields(&input)?;
    let builder_fields = builder_fields(fields, &contract.slots)?;
    emit_component(&input.ident, key, fields, &contract, &builder_fields)
}

fn validate_key(key: &LitStr) -> syn::Result<()> {
    let value = key.value();
    let valid = value.rsplit_once('@').and_then(|(qualified, version)| {
        let (namespace, name) = qualified.split_once('.')?;
        let number = version.parse::<std::num::NonZeroU32>().ok()?;
        (key_part(namespace) && key_part(name) && number.to_string() == version).then_some(())
    });
    valid.ok_or_else(|| syn::Error::new(key.span(), "expected namespace.name@positive_version"))
}

fn key_part(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn property_fields(
    input: &DeriveInput,
) -> syn::Result<&syn::punctuated::Punctuated<syn::Field, Token![,]>> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new(
            input.generics.span(),
            "component structs must declare concrete property types",
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new(input.span(), "Component requires a struct"));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new(
            data.fields.span(),
            "expected named property fields",
        ));
    };
    Ok(&fields.named)
}

enum BuilderField<'a> {
    Property(&'a syn::Field),
    Slot(&'a Slot),
    Key(Ident),
}

impl BuilderField<'_> {
    fn name(&self) -> &Ident {
        match self {
            Self::Property(field) => field.ident.as_ref().expect("named property"),
            Self::Slot(slot) => &slot.name,
            Self::Key(name) => name,
        }
    }

    fn required(&self) -> bool {
        match self {
            Self::Property(field) => !optional(&field.ty),
            Self::Slot(slot) => slot.minimum > 0,
            Self::Key(_) => false,
        }
    }

    fn assignment(&self, runtime: &Path) -> (Tokens, Tokens) {
        let name = self.name();
        match self {
            Self::Property(field) => property_assignment(&field.ty, name, runtime),
            Self::Slot(_) => (
                quote!(impl Into<#runtime::ViewFragment>),
                quote!(self.call.slots.insert(stringify!(#name).into(), value.into());),
            ),
            Self::Key(_) => (
                quote!(impl Into<String>),
                quote!(self.call.key = Some(value.into());),
            ),
        }
    }
}

fn property_assignment(ty: &Type, name: &Ident, runtime: &Path) -> (Tokens, Tokens) {
    if matches!(ty, Type::Path(path) if path.path.is_ident("String")) {
        (
            quote!(impl Into<String>),
            quote!(self.call.properties.insert(stringify!(#name).into(), #runtime::Property::Text(value.into()));),
        )
    } else {
        (
            quote!(#ty),
            quote!(self.call.properties.insert(stringify!(#name).into(), <#ty as #runtime::ComponentProperty>::into_property(value));),
        )
    }
}

fn builder_fields<'a>(
    properties: &'a syn::punctuated::Punctuated<syn::Field, Token![,]>,
    slots: &'a [Slot],
) -> syn::Result<Vec<BuilderField<'a>>> {
    let fields = properties
        .iter()
        .map(BuilderField::Property)
        .chain(slots.iter().map(BuilderField::Slot))
        .chain([BuilderField::Key(format_ident!("key"))])
        .collect::<Vec<_>>();
    validate_builder_fields(&fields, properties, slots)?;
    Ok(fields)
}

fn validate_builder_fields(
    fields: &[BuilderField<'_>],
    properties: &syn::punctuated::Punctuated<syn::Field, Token![,]>,
    slots: &[Slot],
) -> syn::Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    for field in fields {
        let name = field.name();
        if !seen.insert(name.to_string()) {
            return Err(syn::Error::new(
                name.span(),
                "duplicate property, slot or reserved key",
            ));
        }
    }
    for field in properties {
        let name = field.ident.as_ref().expect("named property");
        if ["props", "publication", "site", "view", "slots"].contains(&name.to_string().as_str()) {
            return Err(syn::Error::new(name.span(), "reserved component property"));
        }
    }
    validate_slot_cardinalities(slots)
}

fn validate_slot_cardinalities(slots: &[Slot]) -> syn::Result<()> {
    for slot in slots {
        if slot.minimum > slot.maximum || slot.maximum > 10_000 {
            return Err(syn::Error::new(
                slot.name.span(),
                "invalid slot cardinality",
            ));
        }
    }
    Ok(())
}

fn component_setter(
    field: &BuilderField<'_>,
    index: usize,
    states: &[Ident],
    builder: &Ident,
    runtime: &Path,
) -> Tokens {
    let remaining = states
        .iter()
        .enumerate()
        .filter_map(|(position, state)| (position != index).then_some(state));
    let before = states.iter().enumerate().map(|(position, state)| {
        if position == index {
            quote!(#runtime::__private::Missing)
        } else {
            quote!(#state)
        }
    });
    let after = states.iter().enumerate().map(|(position, state)| {
        if position == index {
            quote!(#runtime::__private::Set)
        } else {
            quote!(#state)
        }
    });
    let name = field.name();
    let (ty, assignment) = field.assignment(runtime);
    quote! {
        impl<#(#remaining),*> #builder<#(#before),*> {
            pub fn #name(mut self, value: #ty) -> #builder<#(#after),*> {
                #assignment
                #builder {call: self.call, state: ::core::marker::PhantomData}
            }
        }
    }
}

fn emit_component(
    name: &Ident,
    key: &LitStr,
    properties: &syn::punctuated::Punctuated<syn::Field, Token![,]>,
    contract: &Contract,
    fields: &[BuilderField<'_>],
) -> syn::Result<Tokens> {
    let runtime = &contract.runtime;
    let builder = format_ident!("{}Builder", name);
    let states = (0..fields.len())
        .map(|index| format_ident!("__S{index}"))
        .collect::<Vec<_>>();
    let missing = fields.iter().map(|_| quote!(#runtime::__private::Missing));
    let prop_schema = properties.iter().map(|field| {
        let name = field.ident.as_ref().expect("named property");
        let ty = &field.ty;
        quote_spanned!(field.span()=>
            (stringify!(#name).into(), #runtime::PropertySchema {
                kind: <#ty as #runtime::ComponentProperty>::property_type(),
                default: <#ty as #runtime::ComponentProperty>::default_property(),
            })
        )
    });
    let props = properties.iter().map(|field| {
        let name = field.ident.as_ref().expect("named property");
        let ty = &field.ty;
        quote_spanned!(field.span()=>
            (stringify!(#name).into(), <#ty as #runtime::ComponentProperty>::into_property(self.#name))
        )
    });
    let slots = contract.slots.iter().map(|slot| {
        let name = &slot.name;
        let minimum = slot.minimum;
        let maximum = slot.maximum;
        quote!((stringify!(#name).into(), #runtime::SlotSchema {minimum: #minimum, maximum: #maximum}))
    });
    let channels = contract
        .channels
        .iter()
        .map(|name| match name.to_string().as_str() {
            "html" => Ok(quote!(#runtime::Channel::Html)),
            "text" => Ok(quote!(#runtime::Channel::Text)),
            _ => Err(syn::Error::new(name.span(), "expected html or text")),
        })
        .collect::<syn::Result<Vec<_>>>()?;
    let setters = fields
        .iter()
        .enumerate()
        .map(|(index, field)| component_setter(field, index, &states, &builder, runtime));
    let required = fields
        .iter()
        .map(BuilderField::required)
        .collect::<Vec<_>>();
    let open = states
        .iter()
        .zip(&required)
        .filter(|(_, r)| !**r)
        .map(|(s, _)| s);
    let built = states.iter().zip(&required).map(|(s, r)| {
        if *r {
            quote!(#runtime::__private::Set)
        } else {
            quote!(#s)
        }
    });
    Ok(quote! {
        impl #runtime::Component for #name {
            fn schema() -> #runtime::ComponentSchema {
                #runtime::ComponentSchema {
                    key: #key.parse().expect("derived component key"),
                    properties: ::std::collections::BTreeMap::from([#(#prop_schema),*]),
                    slots: ::std::collections::BTreeMap::from([#(#slots),*]),
                    channels: [#(#channels),*].into_iter().collect(),
                }
            }

            fn properties(self) -> ::std::collections::BTreeMap<String, #runtime::Property> {
                ::std::collections::BTreeMap::from([#(#props),*])
            }
        }

        pub struct #builder<#(#states),*> {
            call: #runtime::ComponentCall,
            state: ::core::marker::PhantomData<(#(#states,)*)>,
        }

        impl #name {
            pub fn builder() -> #builder<#(#missing),*> {
                let schema = <Self as #runtime::Component>::schema();
                let mut call = #runtime::ComponentCall::new(schema.key);
                for (name, property) in schema.properties {
                    if let Some(value) = property.default {
                        call.properties.insert(name, value);
                    }
                }
                #builder {call, state: ::core::marker::PhantomData}
            }
        }

        #(#setters)*

        impl<#(#open),*> #builder<#(#built),*> {
            pub fn build(self) -> #runtime::ComponentCall {
                self.call
            }
        }
    })
}

struct View {
    runtime: Tokens,
    nodes: Vec<Node>,
}
enum Node {
    Component(Path, Vec<(Ident, Expr)>, Vec<(Ident, Vec<Node>)>),
    Fragment(Expr),
    For(syn::Pat, Expr, Vec<Node>),
    If(Expr, Vec<Node>, Vec<Node>),
}
impl Parse for View {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut runtime = Tokens::new();
        while !input.peek(Token![;]) {
            let token: proc_macro2::TokenTree = input.parse()?;
            runtime.extend([token]);
        }
        input.parse::<Token![;]>()?;
        Ok(Self {
            runtime,
            nodes: nodes(input)?,
        })
    }
}
fn nodes(input: ParseStream) -> syn::Result<Vec<Node>> {
    let mut result = Vec::new();
    while !input.is_empty() {
        result.push(input.parse()?);
    }
    Ok(result)
}

impl Parse for Node {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        if input.peek(Token![for]) {
            parse_loop(input)
        } else if input.peek(Token![if]) {
            parse_conditional(input)
        } else if input.peek(syn::token::Paren) {
            let expression;
            parenthesized!(expression in input);
            Ok(Self::Fragment(expression.parse()?))
        } else {
            parse_component(input)
        }
    }
}

fn parse_loop(input: ParseStream) -> syn::Result<Node> {
    input.parse::<Token![for]>()?;
    let pattern = syn::Pat::parse_multi_with_leading_vert(input)?;
    input.parse::<Token![in]>()?;
    let expression = Expr::parse_without_eager_brace(input)?;
    let body;
    braced!(body in input);
    Ok(Node::For(pattern, expression, nodes(&body)?))
}

fn parse_conditional(input: ParseStream) -> syn::Result<Node> {
    input.parse::<Token![if]>()?;
    let expression = Expr::parse_without_eager_brace(input)?;
    let body;
    braced!(body in input);
    let yes = nodes(&body)?;
    let no = if input.peek(Token![else]) {
        input.parse::<Token![else]>()?;
        let other;
        braced!(other in input);
        nodes(&other)?
    } else {
        Vec::new()
    };
    Ok(Node::If(expression, yes, no))
}

fn parse_component(input: ParseStream) -> syn::Result<Node> {
    let path: Path = input.parse()?;
    let args;
    parenthesized!(args in input);
    let props = parse_properties(&args)?;
    let slots = if input.peek(syn::token::Brace) {
        let body;
        braced!(body in input);
        if has_named_slots(&body)? {
            parse_named_slots(&body)?
        } else {
            vec![(Ident::new("body", Span::call_site()), nodes(&body)?)]
        }
    } else {
        Vec::new()
    };
    Ok(Node::Component(path, props, slots))
}

fn parse_properties(input: ParseStream) -> syn::Result<Vec<(Ident, Expr)>> {
    let mut properties = Vec::new();
    while !input.is_empty() {
        let name = input.parse()?;
        input.parse::<Token![:]>()?;
        properties.push((name, input.parse()?));
        if input.is_empty() {
            break;
        }
        input.parse::<Token![,]>()?;
    }
    Ok(properties)
}

fn has_named_slots(input: ParseStream) -> syn::Result<bool> {
    let probe = input.fork();
    if probe.peek(Ident) && probe.parse::<Ident>()? == "slot" && probe.peek(Ident) {
        probe.parse::<Ident>()?;
        Ok(probe.peek(syn::token::Brace))
    } else {
        Ok(false)
    }
}

fn parse_named_slots(input: ParseStream) -> syn::Result<Vec<(Ident, Vec<Node>)>> {
    let mut slots = Vec::new();
    while !input.is_empty() {
        let keyword: Ident = input.parse()?;
        if keyword != "slot" {
            return Err(syn::Error::new(keyword.span(), "expected named slot"));
        }
        let name = input.parse()?;
        let content;
        braced!(content in input);
        slots.push((name, nodes(&content)?));
    }
    Ok(slots)
}
fn emit(nodes: &[Node], runtime: &Tokens) -> Tokens {
    let output = Ident::new("__berlin_fragment", Span::mixed_site());
    let pieces = nodes.iter().map(|node| match node {
        Node::Fragment(expr) => quote!(#output.0.extend(#runtime::ViewFragment::from(#expr).0);),
        Node::For(pat, expr, body) => {
            let body = emit(body, runtime);
            quote!(for #pat in #expr {#output.0.extend((#body).0);})
        }
        Node::If(expr, yes, no) => {
            let yes = emit(yes, runtime);
            let no = emit(no, runtime);
            quote!(if #expr {#output.0.extend((#yes).0);}else{#output.0.extend((#no).0);})
        }
        Node::Component(path, props, slots) => {
            let setters = props.iter().map(|(name, expr)| quote!(.#name(#expr)));
            let slots = slots.iter().map(|(name, children)| {
                let children = emit(children, runtime);
                quote!(.#name(#children))
            });
            quote!(#output.0.push(#path::builder()#(#setters)*#(#slots)*.build());)
        }
    });
    quote!({let mut #output=#runtime::ViewFragment::default();#(#pieces)* #output})
}
#[proc_macro]
pub fn __view(input: TokenStream) -> TokenStream {
    let v = parse_macro_input!(input as View);
    emit(&v.nodes, &v.runtime).into()
}
