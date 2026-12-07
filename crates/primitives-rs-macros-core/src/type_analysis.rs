//! Type inspection and rewriting visitors for `TsGen` derive.

use syn::visit::Visit;
use syn::visit_mut::VisitMut;
use syn::{GenericArgument, PathArguments, Type};

/// Replaces each listed lifetime with `'static`.
pub(crate) struct StaticLifetimeRewriter {
	pub(crate) lifetimes: Vec<syn::Ident>,
}

impl VisitMut for StaticLifetimeRewriter {
	fn visit_lifetime_mut(&mut self, lifetime: &mut syn::Lifetime) {
		if self.lifetimes.contains(&lifetime.ident) {
			*lifetime = syn::Lifetime::new("'static", lifetime.span());
		}
	}
}

pub(crate) struct ConcreteBounds<'a> {
	pub(crate) params: &'a [syn::Ident],
	pub(crate) types: Vec<Type>,
}

impl<'ast> Visit<'ast> for ConcreteBounds<'_> {
	fn visit_type(&mut self, ty: &'ast Type) {
		if let Type::Path(path) = ty
			&& (path.qself.is_some()
				|| (path.path.leading_colon.is_none()
					&& path
						.path
						.segments
						.first()
						.is_some_and(|first| self.params.contains(&first.ident))))
		{
			self.types.push(ty.clone());
			return;
		}
		syn::visit::visit_type(self, ty);
	}
}

pub(crate) struct SymbolicTypeRewriter<'a> {
	pub(crate) params: &'a [syn::Ident],
	pub(crate) replacements: &'a [syn::Ident],
	pub(crate) self_type: Option<Type>,
}

impl VisitMut for SymbolicTypeRewriter<'_> {
	fn visit_type_mut(&mut self, ty: &mut Type) {
		if let Type::Path(path) = ty
			&& path.qself.is_none()
		{
			if path.path.is_ident("Self")
				&& let Some(replacement) = &self.self_type
			{
				*ty = replacement.clone();
				return;
			}
			if let Some(index) = self
				.params
				.iter()
				.position(|param| path.path.is_ident(param))
			{
				let ident = &self.replacements[index];
				*ty = syn::parse_quote!(__ts_gen_markers::#ident);
				return;
			}
		}
		syn::visit_mut::visit_type_mut(self, ty);
	}
}

struct GenericParameterFinder<'a> {
	params: &'a [syn::Ident],
	found: bool,
}

impl<'ast> Visit<'ast> for GenericParameterFinder<'_> {
	fn visit_type_path(&mut self, path: &'ast syn::TypePath) {
		if path.qself.is_none()
			&& (path.path.is_ident("Self")
				|| self.params.iter().any(|param| path.path.is_ident(param)))
		{
			self.found = true;
		}
		syn::visit::visit_type_path(self, path);
	}
}

pub(crate) struct GenericProjectionFinder<'a> {
	pub(crate) params: &'a [syn::Ident],
	pub(crate) found: bool,
}

impl<'ast> Visit<'ast> for GenericProjectionFinder<'_> {
	fn visit_type_path(&mut self, path: &'ast syn::TypePath) {
		let mut parameters = GenericParameterFinder {
			params: self.params,
			found: false,
		};
		parameters.visit_type_path(path);
		if (path.qself.is_some() && parameters.found)
			|| (path.qself.is_none()
				&& path.path.leading_colon.is_none()
				&& path.path.segments.len() > 1
				&& path
					.path
					.segments
					.first()
					.is_some_and(|first| self.params.contains(&first.ident)))
		{
			self.found = true;
		}
		syn::visit::visit_type_path(self, path);
	}
}

pub(crate) fn path_segments_match(path: &syn::Path, candidates: &[&[&str]]) -> bool {
	let len = path.segments.len();
	candidates.iter().any(|candidate| {
		if candidate.len() != len {
			return false;
		}
		if len == 1 && path.leading_colon.is_some() {
			return false;
		}
		path.segments
			.iter()
			.zip(*candidate)
			.enumerate()
			.all(|(index, (segment, expected))| {
				segment.ident == *expected
					&& (index + 1 == len || matches!(segment.arguments, PathArguments::None))
			})
	})
}

pub(crate) fn is_option_type(ty: &Type) -> bool {
	option_inner_type(ty).is_some()
}

/// The type `T` of a field that is written as `Option<T>`.
pub(crate) fn option_inner_type(ty: &Type) -> Option<&Type> {
	let Type::Path(path) = strip_parens_and_groups(ty) else {
		return None;
	};
	if path.qself.is_some()
		|| !path_segments_match(
			&path.path,
			&[
				&["Option"],
				&["std", "option", "Option"],
				&["core", "option", "Option"],
			],
		) {
		return None;
	}
	let segment = path.path.segments.last()?;
	nth_generic_type(segment, 0)
}

pub(crate) fn reject_non_string_map_key(ty: &Type) -> syn::Result<()> {
	match find_non_string_map_key(ty) {
		Some(key_ty) => Err(syn::Error::new_spanned(
			key_ty,
			"non-string map keys are not supported by TsGen derive; use a manual TsGen implementation",
		)),
		None => Ok(()),
	}
}

fn find_non_string_map_key(ty: &Type) -> Option<&Type> {
	match ty {
		Type::Paren(paren) => find_non_string_map_key(&paren.elem),
		Type::Group(group) => find_non_string_map_key(&group.elem),
		Type::Array(array) => find_non_string_map_key(&array.elem),
		Type::Slice(slice) => find_non_string_map_key(&slice.elem),
		Type::Reference(reference) => find_non_string_map_key(&reference.elem),
		Type::Tuple(tuple) => tuple.elems.iter().find_map(find_non_string_map_key),
		Type::Path(path) if path.qself.is_none() => {
			let segment = path.path.segments.last()?;
			if path_segments_match(
				&path.path,
				&[
					&["HashMap"],
					&["std", "collections", "HashMap"],
					&["std", "collections", "hash_map", "HashMap"],
					&["BTreeMap"],
					&["std", "collections", "BTreeMap"],
					&["std", "collections", "btree_map", "BTreeMap"],
					&["alloc", "collections", "BTreeMap"],
					&["alloc", "collections", "btree_map", "BTreeMap"],
				],
			) {
				let key_ty = nth_generic_type(segment, 0)?;
				if !is_string_type(key_ty) {
					return Some(key_ty);
				}
				return nth_generic_type(segment, 1).and_then(find_non_string_map_key);
			}
			if path_segments_match(
				&path.path,
				&[
					&["Option"],
					&["std", "option", "Option"],
					&["core", "option", "Option"],
					&["Vec"],
					&["std", "vec", "Vec"],
					&["alloc", "vec", "Vec"],
					&["Box"],
					&["std", "boxed", "Box"],
					&["alloc", "boxed", "Box"],
					&["Arc"],
					&["std", "sync", "Arc"],
					&["alloc", "sync", "Arc"],
					&["Zeroizing"],
					&["zeroize", "Zeroizing"],
				],
			) {
				return nth_generic_type(segment, 0).and_then(find_non_string_map_key);
			}
			None
		}
		_ => None,
	}
}

fn strip_parens_and_groups(mut ty: &Type) -> &Type {
	loop {
		match ty {
			Type::Paren(paren) => ty = &paren.elem,
			Type::Group(group) => ty = &group.elem,
			_ => return ty,
		}
	}
}

fn nth_generic_type(segment: &syn::PathSegment, index: usize) -> Option<&Type> {
	let PathArguments::AngleBracketed(args) = &segment.arguments else {
		return None;
	};
	args.args
		.iter()
		.filter_map(|arg| match arg {
			GenericArgument::Type(ty) => Some(ty),
			_ => None,
		})
		.nth(index)
}

fn is_string_type(ty: &Type) -> bool {
	let Type::Path(path) = strip_parens_and_groups(ty) else {
		return false;
	};
	path.qself.is_none()
		&& path
			.path
			.segments
			.last()
			.is_some_and(|segment| matches!(segment.arguments, PathArguments::None))
		&& path_segments_match(
			&path.path,
			&[
				&["String"],
				&["std", "string", "String"],
				&["alloc", "string", "String"],
			],
		)
}
