//! `paranoid` procedural macros.
//!
//! Application code should use `paranoid::audited_sql!`; this crate is an implementation
//! detail.

#![deny(missing_docs)]
#![deny(rustdoc::broken_intra_doc_links)]
#![forbid(unsafe_code)]

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::spanned::Spanned;
use syn::{Expr, Ident, LitStr, Path, Token, parse_macro_input};

mod placement;

/// The expansion of `paranoid::audited_sql!`, which documents the template and its arguments.
///
/// The input is the path of the `paranoid` crate, a comma, and the input of
/// `paranoid::audited_sql!`. That macro passes `$crate` as the path, so the expansion reaches
/// the crate also when a consumer renames the dependency.
#[proc_macro]
pub fn audited_sql(input: TokenStream) -> TokenStream {
	let input = parse_macro_input!(input as AuditedSqlInput);
	match input.expand() {
		Ok(tokens) => tokens.into(),
		Err(error) => error.to_compile_error().into(),
	}
}

struct AuditedSqlInput {
	crate_path: Path,
	template: LitStr,
	arguments: Vec<Argument>,
}

struct Argument {
	name: Ident,
	value: Expr,
}

/// A part of a template: text, in which `{{` and `}}` are already single braces, or a
/// placeholder's name. The parser never produces an empty text.
pub(crate) enum Piece {
	Text(String),
	Placeholder(String),
}

impl Parse for AuditedSqlInput {
	fn parse(input: ParseStream) -> syn::Result<Self> {
		let crate_path = input.call(Path::parse_mod_style)?;
		input.parse::<Token![,]>()?;
		let template: LitStr = input.parse().map_err(|error| {
            syn::Error::new(
                error.span(),
                "audited_sql! requires a string literal as its first argument so that the SQL structure is fixed at compile time",
            )
        })?;
		let mut arguments = Vec::new();
		while !input.is_empty() {
			input.parse::<Token![,]>()?;
			if input.is_empty() {
				break;
			}
			let name: Ident = input.parse()?;
			input.parse::<Token![=]>()?;
			let value: Expr = input.parse()?;
			arguments.push(Argument { name, value });
		}
		Ok(Self {
			crate_path,
			template,
			arguments,
		})
	}
}

impl AuditedSqlInput {
	fn expand(&self) -> syn::Result<TokenStream2> {
		let pieces = parse_template(&self.template.value(), self.template.span())?;
		placement::check_placeholder_placement(&pieces, self.template.span())?;
		self.check_arguments(&pieces)?;

		let crate_path = &self.crate_path;
		if self.arguments.is_empty()
			&& let [Piece::Text(text)] = pieces.as_slice()
		{
			return Ok(quote! {
				#crate_path::__internal::audited_sql_static(#text)
			});
		}

		let builder = Ident::new("audited_sql_builder", Span::mixed_site());
		// The tokens of each check carry the span of the argument's expression so that an
		// argument of a type that is not an argument type is reported there. The temporaries of
		// a `match` scrutinee live until the end of the `match`.
		let checked_arguments = self.arguments.iter().map(|argument| {
			let value = &argument.value;
			quote_spanned! {value.span()=>
				#crate_path::__internal::audited_sql_argument(&(#value))
			}
		});
		let argument_bindings = self
			.arguments
			.iter()
			.map(|argument| argument_binding(&argument.name));
		let steps = pieces.iter().map(|piece| match piece {
			Piece::Text(text) => quote! { #builder.push_text(#text); },
			Piece::Placeholder(name) => {
				let argument = self
					.argument(name)
					.expect("check_arguments found an argument for each placeholder");
				let binding = argument_binding(&argument.name);
				quote! { #builder.push_argument(#binding); }
			}
		});

		Ok(quote! {
			match (#(#checked_arguments,)*) {
				(#(#argument_bindings,)*) => {
					let mut #builder = #crate_path::__internal::AuditedSqlBuilder::new();
					#(#steps)*
					#builder.finish()
				}
			}
		})
	}

	/// The argument named `name`, compared without the `r#` of a raw identifier.
	fn argument(&self, name: &str) -> Option<&Argument> {
		self.arguments
			.iter()
			.find(|argument| argument.name.unraw() == name)
	}

	fn check_arguments(&self, pieces: &[Piece]) -> syn::Result<()> {
		let span = self.template.span();
		for (index, argument) in self.arguments.iter().enumerate() {
			let name = argument.name.unraw().to_string();
			if self.arguments[..index]
				.iter()
				.any(|earlier| earlier.name.unraw() == argument.name.unraw())
			{
				return Err(syn::Error::new(
					argument.name.span(),
					format!("audited_sql! argument `{name}` is given more than once"),
				));
			}
			let used = pieces.iter().any(
				|piece| matches!(piece, Piece::Placeholder(placeholder) if *placeholder == name),
			);
			if !used {
				return Err(syn::Error::new(
					argument.name.span(),
					format!("audited_sql! argument `{name}` is not used by the template"),
				));
			}
		}
		for piece in pieces {
			if let Piece::Placeholder(name) = piece
				&& self.argument(name).is_none()
			{
				return Err(syn::Error::new(
					span,
					format!("audited_sql! placeholder `{{{name}}}` has no argument named `{name}`"),
				));
			}
		}
		Ok(())
	}
}

/// The local binding of an argument, with mixed-site hygiene so that it cannot collide with a
/// name of the caller.
fn argument_binding(name: &Ident) -> Ident {
	format_ident!("audited_sql_argument_{}", name, span = Span::mixed_site())
}

fn parse_template(template: &str, span: Span) -> syn::Result<Vec<Piece>> {
	if template.is_empty() {
		return Err(syn::Error::new(
			span,
			"audited_sql! template is empty; write the SQL statement in the template",
		));
	}
	let mut pieces = Vec::new();
	let mut text = String::new();
	let mut characters = template.chars().peekable();
	while let Some(character) = characters.next() {
		match character {
			'{' if characters.peek() == Some(&'{') => {
				characters.next();
				text.push('{');
			}
			'}' if characters.peek() == Some(&'}') => {
				characters.next();
				text.push('}');
			}
			'}' => {
				return Err(syn::Error::new(
					span,
					"audited_sql! template has a `}` without a matching `{`; write `}}` for a literal brace",
				));
			}
			'{' => {
				let mut name = String::new();
				loop {
					match characters.next() {
						Some('}') => break,
						Some(next) => name.push(next),
						None => {
							return Err(syn::Error::new(
								span,
								"audited_sql! template has a `{` without a closing `}`; write `{{` for a literal brace",
							));
						}
					}
				}
				if !is_placeholder_name(&name) {
					return Err(syn::Error::new(
						span,
						format!(
							"audited_sql! placeholder `{{{name}}}` is not a name; placeholders are `{{name}}` with a name of ASCII letters, digits, and underscores that does not start with a digit"
						),
					));
				}
				if !text.is_empty() {
					pieces.push(Piece::Text(std::mem::take(&mut text)));
				}
				pieces.push(Piece::Placeholder(name));
			}
			other => text.push(other),
		}
	}
	if !text.is_empty() {
		pieces.push(Piece::Text(text));
	}
	Ok(pieces)
}

fn is_placeholder_name(name: &str) -> bool {
	let mut characters = name.chars();
	characters
		.next()
		.is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
		&& characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
}
