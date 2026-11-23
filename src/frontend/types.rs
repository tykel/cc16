use crate::frontend::ast::TypeQuals;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TypeId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StructId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EnumId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitfieldLayout {
    pub unit_ty: TypeId,
    pub bit_offset: u8,
    pub bit_width: u8,
    pub signed: bool,
}

#[derive(Debug, Clone)]
pub struct FieldLayout {
    pub name: Option<String>,
    pub ty: TypeId,
    pub byte_offset: u16,
    pub bitfield: Option<BitfieldLayout>,
}

#[derive(Debug, Clone)]
pub struct StructDef {
    pub name: Option<String>,
    pub is_union: bool,
    pub complete: bool,
    pub size: u16,
    pub align: u16,
    pub fields: Vec<FieldLayout>,
}

#[derive(Debug, Clone)]
pub struct EnumDef {
    pub name: Option<String>,
    pub complete: bool,
    pub is_unsigned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeKind {
    Void,
    Bool,
    Int {
        bits: u8,
        signed: bool,
    },
    Pointer {
        pointee: TypeId,
        quals: TypeQuals,
    },
    Array {
        elem: TypeId,
        len: Option<u16>,
    },
    Func {
        ret: TypeId,
        params: Vec<TypeId>,
        variadic: bool,
        unspecified_params: bool,
    },
    Struct(StructId),
    Union(StructId),
    Enum(EnumId),
}

#[derive(Debug, Clone)]
pub struct TypeEntry {
    pub kind: TypeKind,
    pub quals: TypeQuals,
}

#[derive(Debug, Clone)]
pub struct TypeArena {
    entries: Vec<TypeEntry>,
    structs: Vec<StructDef>,
    enums: Vec<EnumDef>,

    // Cached primitive TypeIds
    pub ty_void: TypeId,
    pub ty_bool: TypeId,
    pub ty_i8: TypeId,
    pub ty_u8: TypeId,
    pub ty_i16: TypeId,
    pub ty_u16: TypeId,
    pub ty_void_ptr: TypeId,
    pub ty_char_ptr: TypeId,
    pub ty_const_char_ptr: TypeId,
}

impl Default for TypeArena {
    fn default() -> Self {
        Self::new()
    }
}

impl TypeArena {
    pub fn new() -> Self {
        let mut a = Self {
            entries: Vec::new(),
            structs: Vec::new(),
            enums: Vec::new(),
            ty_void: TypeId(0),
            ty_bool: TypeId(0),
            ty_i8: TypeId(0),
            ty_u8: TypeId(0),
            ty_i16: TypeId(0),
            ty_u16: TypeId(0),
            ty_void_ptr: TypeId(0),
            ty_char_ptr: TypeId(0),
            ty_const_char_ptr: TypeId(0),
        };
        a.ty_void = a.intern(TypeKind::Void, TypeQuals::default());
        a.ty_bool = a.intern(TypeKind::Bool, TypeQuals::default());
        a.ty_i8 = a.intern(TypeKind::Int { bits: 8, signed: true }, TypeQuals::default());
        a.ty_u8 = a.intern(TypeKind::Int { bits: 8, signed: false }, TypeQuals::default());
        a.ty_i16 = a.intern(TypeKind::Int { bits: 16, signed: true }, TypeQuals::default());
        a.ty_u16 = a.intern(TypeKind::Int { bits: 16, signed: false }, TypeQuals::default());
        a.ty_void_ptr = a.ptr_to(a.ty_void);
        a.ty_char_ptr = a.ptr_to(a.ty_i8);
        let const_char = a.with_quals(
            a.ty_i8,
            TypeQuals {
                is_const: true,
                ..TypeQuals::default()
            },
        );
        a.ty_const_char_ptr = a.ptr_to(const_char);
        a
    }

    pub fn intern(&mut self, kind: TypeKind, quals: TypeQuals) -> TypeId {
        for (i, e) in self.entries.iter().enumerate() {
            if e.kind == kind && e.quals == quals {
                return TypeId(i as u32);
            }
        }
        let id = TypeId(self.entries.len() as u32);
        self.entries.push(TypeEntry { kind, quals });
        id
    }

    pub fn get(&self, id: TypeId) -> &TypeEntry {
        &self.entries[id.0 as usize]
    }

    pub fn kind(&self, id: TypeId) -> &TypeKind {
        &self.entries[id.0 as usize].kind
    }

    pub fn quals(&self, id: TypeId) -> TypeQuals {
        self.entries[id.0 as usize].quals
    }

    pub fn with_quals(&mut self, id: TypeId, extra: TypeQuals) -> TypeId {
        let entry = self.entries[id.0 as usize].clone();
        let merged = TypeQuals {
            is_const: entry.quals.is_const || extra.is_const,
            is_volatile: entry.quals.is_volatile || extra.is_volatile,
            is_restrict: entry.quals.is_restrict || extra.is_restrict,
        };
        self.intern(entry.kind, merged)
    }

    pub fn unqualified(&mut self, id: TypeId) -> TypeId {
        let kind = self.entries[id.0 as usize].kind.clone();
        self.intern(kind, TypeQuals::default())
    }

    pub fn ptr_to(&mut self, pointee: TypeId) -> TypeId {
        self.intern(
            TypeKind::Pointer {
                pointee,
                quals: TypeQuals::default(),
            },
            TypeQuals::default(),
        )
    }

    pub fn ptr_to_qual(&mut self, pointee: TypeId, quals: TypeQuals) -> TypeId {
        self.intern(TypeKind::Pointer { pointee, quals }, quals)
    }

    pub fn array_of(&mut self, elem: TypeId, len: Option<u16>) -> TypeId {
        self.intern(TypeKind::Array { elem, len }, TypeQuals::default())
    }

    pub fn func_ty(
        &mut self,
        ret: TypeId,
        params: Vec<TypeId>,
        variadic: bool,
        unspecified_params: bool,
    ) -> TypeId {
        self.intern(
            TypeKind::Func {
                ret,
                params,
                variadic,
                unspecified_params,
            },
            TypeQuals::default(),
        )
    }

    pub fn new_struct(&mut self, name: Option<String>, is_union: bool) -> StructId {
        let id = StructId(self.structs.len() as u32);
        self.structs.push(StructDef {
            name,
            is_union,
            complete: false,
            size: 0,
            align: 1,
            fields: Vec::new(),
        });
        id
    }

    pub fn struct_def(&self, id: StructId) -> &StructDef {
        &self.structs[id.0 as usize]
    }

    pub fn struct_def_mut(&mut self, id: StructId) -> &mut StructDef {
        &mut self.structs[id.0 as usize]
    }

    pub fn new_enum(&mut self, name: Option<String>) -> EnumId {
        let id = EnumId(self.enums.len() as u32);
        self.enums.push(EnumDef {
            name,
            complete: false,
            is_unsigned: false,
        });
        id
    }

    pub fn enum_def(&self, id: EnumId) -> &EnumDef {
        &self.enums[id.0 as usize]
    }

    pub fn enum_def_mut(&mut self, id: EnumId) -> &mut EnumDef {
        &mut self.enums[id.0 as usize]
    }

    /// Computes and stores layout for a struct or union definition.
    pub fn complete_struct(
        &mut self,
        id: StructId,
        raw_fields: Vec<(Option<String>, TypeId, Option<u8>)>,
    ) {
        let is_union = self.structs[id.0 as usize].is_union;
        let mut fields = Vec::with_capacity(raw_fields.len());
        let mut max_align: u16 = 1;

        if is_union {
            let mut max_size: u16 = 0;
            for (name, ty, bf_width) in raw_fields {
                if let Some(width) = bf_width {
                    if width == 0 {
                        continue;
                    }
                    let (unit_ty, unit_size, unit_align, signed) = self.bitfield_unit_info(ty);
                    max_align = max_align.max(unit_align);
                    max_size = max_size.max(unit_size);
                    fields.push(FieldLayout {
                        name,
                        ty,
                        byte_offset: 0,
                        bitfield: Some(BitfieldLayout {
                            unit_ty,
                            bit_offset: 0,
                            bit_width: width,
                            signed,
                        }),
                    });
                } else {
                    let fsize = self.size_of(ty);
                    let falign = self.align_of(ty).max(1);
                    max_align = max_align.max(falign);
                    max_size = max_size.max(fsize);
                    fields.push(FieldLayout {
                        name,
                        ty,
                        byte_offset: 0,
                        bitfield: None,
                    });
                }
            }
            let total = align_up(max_size, max_align);
            let def = &mut self.structs[id.0 as usize];
            def.fields = fields;
            def.size = total;
            def.align = max_align;
            def.complete = true;
            return;
        }

        // Struct layout with LSB-first bitfield packing
        let mut cur_offset: u16 = 0;
        let mut open_bf: Option<(TypeId, u16, u8, u8)> = None; // (unit_ty, byte_off, bits_used, unit_bits)

        for (name, ty, bf_width) in raw_fields {
            if let Some(width) = bf_width {
                let (unit_ty, unit_size, unit_align, signed) = self.bitfield_unit_info(ty);
                let unit_bits = (unit_size * 8) as u8;
                if width == 0 {
                    open_bf = None;
                    cur_offset = align_up(cur_offset, unit_align);
                    continue;
                }
                max_align = max_align.max(unit_align);
                let fits = matches!(open_bf, Some((_, _, used, u_bits)) if u_bits == unit_bits && used + width <= u_bits);
                if fits {
                    let (u_ty, byte_off, used, u_bits) = open_bf.unwrap();
                    fields.push(FieldLayout {
                        name,
                        ty,
                        byte_offset: byte_off,
                        bitfield: Some(BitfieldLayout {
                            unit_ty: u_ty,
                            bit_offset: used,
                            bit_width: width,
                            signed,
                        }),
                    });
                    open_bf = Some((u_ty, byte_off, used + width, u_bits));
                } else {
                    cur_offset = align_up(cur_offset, unit_align);
                    let byte_off = cur_offset;
                    cur_offset += unit_size;
                    fields.push(FieldLayout {
                        name,
                        ty,
                        byte_offset: byte_off,
                        bitfield: Some(BitfieldLayout {
                            unit_ty,
                            bit_offset: 0,
                            bit_width: width,
                            signed,
                        }),
                    });
                    open_bf = Some((unit_ty, byte_off, width, unit_bits));
                }
            } else {
                open_bf = None;
                let fsize = self.size_of(ty);
                let falign = self.align_of(ty).max(1);
                max_align = max_align.max(falign);
                cur_offset = align_up(cur_offset, falign);
                fields.push(FieldLayout {
                    name,
                    ty,
                    byte_offset: cur_offset,
                    bitfield: None,
                });
                cur_offset += fsize;
            }
        }

        let total = align_up(cur_offset, max_align);
        let def = &mut self.structs[id.0 as usize];
        def.fields = fields;
        def.size = total;
        def.align = max_align;
        def.complete = true;
    }

    fn bitfield_unit_info(&self, ty: TypeId) -> (TypeId, u16, u16, bool) {
        match self.kind(ty) {
            TypeKind::Bool => (self.ty_u8, 1, 1, false),
            TypeKind::Int { bits: 8, signed } => {
                (if *signed { self.ty_i8 } else { self.ty_u8 }, 1, 1, *signed)
            }
            TypeKind::Int { bits: 16, signed } => (
                if *signed { self.ty_i16 } else { self.ty_u16 },
                2,
                2,
                *signed,
            ),
            TypeKind::Enum(eid) => {
                let signed = !self.enum_def(*eid).is_unsigned;
                (if signed { self.ty_i16 } else { self.ty_u16 }, 2, 2, signed)
            }
            _ => (self.ty_u16, 2, 2, false),
        }
    }

    /// Finds a named field in a struct/union, descending into anonymous struct/union members.
    /// Returns `(total_byte_offset, FieldLayout)` where `FieldLayout.byte_offset` is updated.
    pub fn find_field(&self, sid: StructId, field_name: &str) -> Option<FieldLayout> {
        let def = self.struct_def(sid);
        for f in &def.fields {
            if f.name.as_deref() == Some(field_name) {
                return Some(f.clone());
            }
            if f.name.is_none() && f.bitfield.is_none() {
                if let TypeKind::Struct(sub_id) | TypeKind::Union(sub_id) = self.kind(f.ty) {
                    if let Some(mut sub) = self.find_field(*sub_id, field_name) {
                        sub.byte_offset += f.byte_offset;
                        return Some(sub);
                    }
                }
            }
        }
        None
    }

    pub fn size_of(&self, id: TypeId) -> u16 {
        match self.kind(id) {
            TypeKind::Void => 0,
            TypeKind::Bool => 1,
            TypeKind::Int { bits, .. } => (*bits as u16) / 8,
            TypeKind::Pointer { .. } => 2,
            TypeKind::Array { elem, len } => self.size_of(*elem).saturating_mul(len.unwrap_or(0)),
            TypeKind::Func { .. } => 2,
            TypeKind::Struct(sid) | TypeKind::Union(sid) => self.struct_def(*sid).size,
            TypeKind::Enum(_) => 2,
        }
    }

    pub fn align_of(&self, id: TypeId) -> u16 {
        match self.kind(id) {
            TypeKind::Void => 1,
            TypeKind::Bool => 1,
            TypeKind::Int { bits, .. } => (*bits as u16) / 8,
            TypeKind::Pointer { .. } => 2,
            TypeKind::Array { elem, .. } => self.align_of(*elem),
            TypeKind::Func { .. } => 2,
            TypeKind::Struct(sid) | TypeKind::Union(sid) => self.struct_def(*sid).align,
            TypeKind::Enum(_) => 2,
        }
    }

    pub fn is_complete(&self, id: TypeId) -> bool {
        match self.kind(id) {
            TypeKind::Void => false,
            TypeKind::Array { elem, len } => len.is_some() && self.is_complete(*elem),
            TypeKind::Struct(sid) | TypeKind::Union(sid) => self.struct_def(*sid).complete,
            TypeKind::Func { .. } => false,
            _ => true,
        }
    }

    pub fn is_void(&self, id: TypeId) -> bool {
        matches!(self.kind(id), TypeKind::Void)
    }

    pub fn is_bool(&self, id: TypeId) -> bool {
        matches!(self.kind(id), TypeKind::Bool)
    }

    pub fn is_integer(&self, id: TypeId) -> bool {
        matches!(
            self.kind(id),
            TypeKind::Bool | TypeKind::Int { .. } | TypeKind::Enum(_)
        )
    }

    pub fn is_signed(&self, id: TypeId) -> bool {
        match self.kind(id) {
            TypeKind::Int { signed, .. } => *signed,
            TypeKind::Enum(eid) => !self.enum_def(*eid).is_unsigned,
            _ => false,
        }
    }

    pub fn is_unsigned(&self, id: TypeId) -> bool {
        match self.kind(id) {
            TypeKind::Bool => true,
            TypeKind::Int { signed, .. } => !*signed,
            TypeKind::Enum(eid) => self.enum_def(*eid).is_unsigned,
            TypeKind::Pointer { .. } => true,
            _ => false,
        }
    }

    pub fn is_pointer(&self, id: TypeId) -> bool {
        matches!(self.kind(id), TypeKind::Pointer { .. })
    }

    pub fn is_array(&self, id: TypeId) -> bool {
        matches!(self.kind(id), TypeKind::Array { .. })
    }

    pub fn is_func(&self, id: TypeId) -> bool {
        matches!(self.kind(id), TypeKind::Func { .. })
    }

    pub fn is_aggregate(&self, id: TypeId) -> bool {
        matches!(self.kind(id), TypeKind::Struct(_) | TypeKind::Union(_))
    }

    pub fn is_scalar(&self, id: TypeId) -> bool {
        self.is_integer(id) || self.is_pointer(id)
    }

    pub fn pointee(&self, id: TypeId) -> Option<TypeId> {
        match self.kind(id) {
            TypeKind::Pointer { pointee, .. } => Some(*pointee),
            _ => None,
        }
    }

    pub fn integer_promote(&self, id: TypeId) -> TypeId {
        match self.kind(id) {
            TypeKind::Bool | TypeKind::Int { bits: 8, .. } => self.ty_i16,
            TypeKind::Int { bits: 16, signed } => {
                if *signed {
                    self.ty_i16
                } else {
                    self.ty_u16
                }
            }
            TypeKind::Enum(eid) => {
                if self.enum_def(*eid).is_unsigned {
                    self.ty_u16
                } else {
                    self.ty_i16
                }
            }
            _ => id,
        }
    }

    pub fn bitfield_promote(&self, bf: &BitfieldLayout) -> TypeId {
        // C99 6.3.1.1: if all values fit in signed `int` (16-bit), promote to `int`, else `unsigned int`.
        if !bf.signed && bf.bit_width >= 16 {
            self.ty_u16
        } else {
            self.ty_i16
        }
    }

    pub fn usual_arith_conv(&self, a: TypeId, b: TypeId) -> TypeId {
        let pa = self.integer_promote(a);
        let pb = self.integer_promote(b);
        if self.is_unsigned(pa) || self.is_unsigned(pb) {
            self.ty_u16
        } else {
            self.ty_i16
        }
    }

    /// Decay array -> pointer to element, function -> pointer to function.
    pub fn decay(&mut self, id: TypeId) -> TypeId {
        match self.kind(id).clone() {
            TypeKind::Array { elem, .. } => self.ptr_to(elem),
            TypeKind::Func { .. } => self.ptr_to(id),
            _ => id,
        }
    }

    pub fn is_char_array(&self, id: TypeId) -> Option<Option<u16>> {
        if let TypeKind::Array { elem, len } = *self.kind(id) {
            if matches!(self.kind(elem), TypeKind::Int { bits: 8, .. }) {
                return Some(len);
            }
        }
        None
    }
}

pub fn align_up(val: u16, align: u16) -> u16 {
    if align <= 1 {
        return val;
    }
    let rem = val % align;
    if rem == 0 {
        val
    } else {
        val + (align - rem)
    }
}
