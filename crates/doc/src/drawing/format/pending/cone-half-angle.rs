//! A cone dimension may save `half` (`above`, `below`, `left` or `right`): the angle of the cone's
//! silhouette on that side of its axis, along the view's own axes, against the axis, half its
//! included angle. Older drawings have no such field and keep the included angle between both
//! silhouettes. The last release warns about the newer drawing format, opens what it can read and
//! keeps the rest.
