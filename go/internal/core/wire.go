package core

import (
	"encoding/binary"
	"math"
)

// Reader reads the binary data the module writes: little-endian integers, and strings and lists that start with a
// u32 length. Reading past the end sets an error flag and returns zero values.
type Reader struct {
	data []byte
	bad  bool
}

// NewReader reads data.
func NewReader(data []byte) Reader { return Reader{data: data} }

func (r *Reader) take(n int) []byte {
	if r.bad || n < 0 || len(r.data) < n {
		r.bad = true
		return nil
	}
	b := r.data[:n]
	r.data = r.data[n:]
	return b
}

// U8 reads a byte.
func (r *Reader) U8() byte {
	b := r.take(1)
	if b == nil {
		return 0
	}
	return b[0]
}

// U32 reads a u32.
func (r *Reader) U32() uint32 {
	b := r.take(4)
	if b == nil {
		return 0
	}
	return binary.LittleEndian.Uint32(b)
}

// Len reads a u32 length or count, as an int.
func (r *Reader) Len() int {
	n := int(r.U32())
	if n > len(r.data) && n > 1<<24 {
		r.bad = true
		return 0
	}
	return n
}

// I64 reads an i64.
func (r *Reader) I64() int64 {
	b := r.take(8)
	if b == nil {
		return 0
	}
	return int64(binary.LittleEndian.Uint64(b))
}

// F64 reads an f64 from its bits.
func (r *Reader) F64() float64 {
	b := r.take(8)
	if b == nil {
		return 0
	}
	return math.Float64frombits(binary.LittleEndian.Uint64(b))
}

// Str reads a string, copying it out of the module's memory.
func (r *Reader) Str() string {
	return string(r.take(r.Len()))
}

// Strs reads a list of strings.
func (r *Reader) Strs() []string {
	n := r.Len()
	out := make([]string, 0, min(n, 64))
	for k := 0; k < n && !r.bad; k++ {
		out = append(out, r.Str())
	}
	return out
}

// Value reads a tagged value: nil, bool, int64, float64, string, []any, or map[string]any.
func (r *Reader) Value() any {
	switch r.U8() {
	case 0:
		return nil
	case 1:
		return false
	case 2:
		return true
	case 3:
		return r.I64()
	case 4:
		return r.F64()
	case 5:
		return r.Str()
	case 6:
		n := r.Len()
		out := make([]any, 0, min(n, 64))
		for k := 0; k < n && !r.bad; k++ {
			out = append(out, r.Value())
		}
		return out
	case 7:
		n := r.Len()
		out := make(map[string]any, min(n, 64))
		for k := 0; k < n && !r.bad; k++ {
			name := r.Str()
			out[name] = r.Value()
		}
		return out
	}
	r.bad = true
	return nil
}

// Err reports whether a read went past the end of the data or met a tag it does not know.
func (r *Reader) Err() bool { return r.bad }

// Writer writes the binary data the module reads.
type Writer struct{ Buf []byte }

// U8 writes a byte.
func (w *Writer) U8(v byte) { w.Buf = append(w.Buf, v) }

// U32 writes a u32.
func (w *Writer) U32(v uint32) { w.Buf = binary.LittleEndian.AppendUint32(w.Buf, v) }

// I32 writes an i32.
func (w *Writer) I32(v int32) { w.U32(uint32(v)) }

// Str writes a string.
func (w *Writer) Str(s string) {
	w.U32(uint32(len(s)))
	w.Buf = append(w.Buf, s...)
}
