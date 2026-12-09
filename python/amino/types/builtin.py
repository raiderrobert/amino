"""The built-in custom types of SPEC.md section 5.7, checked by the Rust core."""

import functools

from amino import _core

from .registry import TypeRegistry

BUILTIN_TYPES = ("ipv4", "ipv6", "cidr", "email", "uuid")


def register_builtin_types(registry: TypeRegistry) -> None:
    for name in BUILTIN_TYPES:
        registry.register_type(name, base="Str", validator=functools.partial(_core.builtin_type_accepts, name))
