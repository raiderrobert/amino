package amino

import (
	"encoding/binary"
	"encoding/json"
	"errors"
	"math"
	"reflect"
	"unicode/utf8"
)

const maxDepth = 128

var errNoJSON = errors.New("the value has no form in the JSON data model")

// Value tags the core reads (rust/amino-ffi).
const (
	tagNull byte = iota
	tagFalse
	tagTrue
	tagInt
	tagFloat
	tagStr
	tagList
	tagObject
	tagOpaque
	tagDecimal
)

// encoder writes Go values in the binary form the core reads, as records or as what a callback returned. Records
// follow SPEC.md §8.1: Go's integer and floating-point types are numbers with the value they hold, a map with string
// keys is an object, and a slice or array is an array. Numbers keep their exact values; a json.Number is read as the
// decimal number it holds. A value with no form in the JSON data model, such as a struct, a function, a channel, a
// container that contains itself, or one nested deeper than 128 levels, conforms to no type, and so does a string
// that is not valid UTF-8; when strict, such a value is an error instead.
type encoder struct {
	buf    []byte
	path   []uintptr
	strict bool
	err    error
}

func (w *encoder) tag(t byte) { w.buf = append(w.buf, t) }

func (w *encoder) count(n int) { w.buf = binary.LittleEndian.AppendUint32(w.buf, uint32(n)) }

func (w *encoder) opaque() {
	if w.strict && w.err == nil {
		w.err = errNoJSON
	}
	w.tag(tagOpaque)
}

func (w *encoder) str(s string) {
	if w.strict && !utf8.ValidString(s) {
		w.opaque()
		return
	}
	w.tag(tagStr)
	w.count(len(s))
	w.buf = append(w.buf, s...)
}

func (w *encoder) int(v int64) {
	w.tag(tagInt)
	w.buf = binary.LittleEndian.AppendUint64(w.buf, uint64(v))
}

func (w *encoder) uint(v uint64) {
	if v <= math.MaxInt64 {
		w.int(int64(v))
		return
	}
	w.tag(tagDecimal)
	var digits [20]byte
	i := len(digits)
	for ; v > 0; v /= 10 {
		i--
		digits[i] = byte('0' + v%10)
	}
	w.count(len(digits) - i)
	w.buf = append(w.buf, digits[i:]...)
}

func (w *encoder) float(f float64) {
	if w.strict && (math.IsNaN(f) || math.IsInf(f, 0)) {
		w.opaque()
		return
	}
	w.tag(tagFloat)
	w.buf = binary.LittleEndian.AppendUint64(w.buf, math.Float64bits(f))
}

func (w *encoder) value(v any) {
	switch x := v.(type) {
	case nil:
		w.tag(tagNull)
	case string:
		w.str(x)
	case bool:
		if x {
			w.tag(tagTrue)
		} else {
			w.tag(tagFalse)
		}
	case int:
		w.int(int64(x))
	case int64:
		w.int(x)
	case int32:
		w.int(int64(x))
	case uint64:
		w.uint(x)
	case float64:
		w.float(x)
	case json.Number:
		w.tag(tagDecimal)
		w.count(len(x))
		w.buf = append(w.buf, x...)
	case map[string]any:
		if !w.enter(reflect.ValueOf(x).Pointer()) {
			return
		}
		w.tag(tagObject)
		w.count(len(x))
		for k, e := range x {
			w.count(len(k))
			w.buf = append(w.buf, k...)
			w.value(e)
		}
		w.path = w.path[:len(w.path)-1]
	case []any:
		if !w.enter(reflect.ValueOf(x).Pointer()) {
			return
		}
		w.tag(tagList)
		w.count(len(x))
		for _, e := range x {
			w.value(e)
		}
		w.path = w.path[:len(w.path)-1]
	default:
		w.reflected(reflect.ValueOf(v))
	}
}

// enter starts writing a container, unless it is already being written or the nesting is too deep.
func (w *encoder) enter(p uintptr) bool {
	if len(w.path) >= maxDepth {
		w.opaque()
		return false
	}
	if p != 0 {
		for _, q := range w.path {
			if q == p {
				w.opaque()
				return false
			}
		}
	}
	w.path = append(w.path, p)
	return true
}

func (w *encoder) reflected(v reflect.Value) {
	switch v.Kind() {
	case reflect.Bool:
		w.value(v.Bool())
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64:
		w.int(v.Int())
	case reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64, reflect.Uintptr:
		w.uint(v.Uint())
	case reflect.Float32, reflect.Float64:
		w.float(v.Float())
	case reflect.String:
		w.str(v.String())
	case reflect.Pointer, reflect.Interface:
		if v.IsNil() {
			w.tag(tagNull)
			return
		}
		if v.Kind() == reflect.Interface {
			w.value(v.Elem().Interface())
			return
		}
		if !w.enter(v.Pointer()) {
			return
		}
		w.value(v.Elem().Interface())
		w.path = w.path[:len(w.path)-1]
	case reflect.Slice, reflect.Array:
		var p uintptr
		if v.Kind() == reflect.Slice {
			if v.IsNil() {
				w.tag(tagNull)
				return
			}
			p = v.Pointer()
		}
		if !w.enter(p) {
			return
		}
		w.tag(tagList)
		w.count(v.Len())
		for i := 0; i < v.Len(); i++ {
			w.value(v.Index(i).Interface())
		}
		w.path = w.path[:len(w.path)-1]
	case reflect.Map:
		if v.Type().Key().Kind() != reflect.String {
			w.opaque()
			return
		}
		if v.IsNil() {
			w.tag(tagNull)
			return
		}
		if !w.enter(v.Pointer()) {
			return
		}
		w.tag(tagObject)
		w.count(v.Len())
		for it := v.MapRange(); it.Next(); {
			k := it.Key().String()
			w.count(len(k))
			w.buf = append(w.buf, k...)
			w.value(it.Value().Interface())
		}
		w.path = w.path[:len(w.path)-1]
	default:
		w.opaque()
	}
}

// records writes decisions as a list of records. Only the declared top-level fields are written, since the core
// ignores the others. A nil map is an empty record.
func (w *encoder) records(decisions []map[string]any, declared map[string]bool) {
	w.count(len(decisions))
	for _, d := range decisions {
		w.tag(tagObject)
		at := len(w.buf)
		w.count(0)
		n := 0
		for k, v := range d {
			if !declared[k] {
				continue
			}
			n++
			w.count(len(k))
			w.buf = append(w.buf, k...)
			w.path = w.path[:0]
			w.value(v)
		}
		binary.LittleEndian.PutUint32(w.buf[at:], uint32(n))
	}
}
