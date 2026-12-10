package amino

import "sort"

// MatchConfig selects how rule results are aggregated into a MatchResult.
type MatchConfig struct {
	Mode      string   // "all" (default), "first", "inverse", "score"
	Key       string   // first: the Rule.Meta key to order by
	Order     string   // first: "asc" (default) or "desc"
	Aggregate string   // score: "sum" (the only aggregate)
	Threshold *float64 // score: when set and met, Matched lists the rules whose outcome was true
}

// MatchResult is the outcome of evaluating a rule set against one record.
type MatchResult struct {
	ID       any      // the record's "id" value, if any
	Matched  []string // rule ids that matched (all, first, score with threshold)
	Excluded []string // rule ids that did not match (inverse)
	Score    *float64 // the aggregate (score)
	// Warnings has one message per field path loose mode made missing (SPEC.md §8.5).
	Warnings []string
	// Diagnostics gives the same warnings with their code and field path.
	Diagnostics []Diagnostic
}

// Diagnostic is a problem loose record validation found: a field it treated as missing.
type Diagnostic struct {
	Code    Code // CodeRecordValidation
	Field   string
	Message string
}

func toFloat(v any) (float64, bool) {
	switch x := v.(type) {
	case int:
		return float64(x), true
	case int8:
		return float64(x), true
	case int16:
		return float64(x), true
	case int32:
		return float64(x), true
	case int64:
		return float64(x), true
	case uint:
		return float64(x), true
	case uint8:
		return float64(x), true
	case uint16:
		return float64(x), true
	case uint32:
		return float64(x), true
	case uint64:
		return float64(x), true
	case float32:
		return float64(x), true
	case float64:
		return x, x == x
	}
	return 0, false
}

// match aggregates the outcomes for record k. A rule matches only when its outcome is true (SPEC.md §9.8).
func (c *CompiledRules) match(id any, ev evaluation, k int) MatchResult {
	paths := ev.warnings[k]
	out := MatchResult{ID: id, Matched: []string{}, Excluded: []string{}, Warnings: make([]string, len(paths)), Diagnostics: make([]Diagnostic, len(paths))}
	for i, p := range paths {
		out.Warnings[i] = "Field '" + p + "' is missing or does not conform to the schema, so it is treated as missing"
		out.Diagnostics[i] = Diagnostic{Code: CodeRecordValidation, Field: p, Message: out.Warnings[i]}
	}
	isTrue := func(i int) bool {
		o := ev.outcomes[i][k]
		return o.Kind == OutcomeValue && o.Value == true
	}
	switch c.cfg.Mode {
	case "", "all":
		for i, r := range c.rules {
			if isTrue(i) {
				out.Matched = append(out.Matched, r.id)
			}
		}
	case "first":
		var matched []int
		for i := range c.rules {
			if isTrue(i) {
				matched = append(matched, i)
			}
		}
		if len(matched) == 0 {
			return out
		}
		if key := c.cfg.Key; key != "" {
			desc := c.cfg.Order == "desc"
			keyOf := func(i int) (float64, bool) { return toFloat(c.rules[i].meta[key]) }
			sort.SliceStable(matched, func(a, b int) bool {
				x, xok := keyOf(matched[a])
				y, yok := keyOf(matched[b])
				switch {
				case !xok:
					return false
				case !yok:
					return true
				case desc:
					return x > y
				default:
					return x < y
				}
			})
		}
		out.Matched = []string{c.rules[matched[0]].id}
	case "inverse":
		for i, r := range c.rules {
			if !isTrue(i) {
				out.Excluded = append(out.Excluded, r.id)
			}
		}
	case "score":
		total := 0.0
		for i := range c.rules {
			o := ev.outcomes[i][k]
			if o.Kind != OutcomeValue {
				continue
			}
			switch v := o.Value.(type) {
			case bool:
				if v {
					total++
				}
			case int64:
				total += float64(v)
			case float64:
				total += v
			}
		}
		out.Score = &total
		if c.cfg.Threshold != nil && total >= *c.cfg.Threshold {
			for i, r := range c.rules {
				if isTrue(i) {
					out.Matched = append(out.Matched, r.id)
				}
			}
		}
	}
	return out
}
