// Careful, normal, quick: from how certain a number has to be before a photo is sorted by it.

export const CARE = [[85, 'careful'], [60, 'normal'], [30, 'quick']];

/** The one of these that is nearest. */
export const care = (strictness) => CARE.reduce((a, b) => (Math.abs(b[0] - strictness) < Math.abs(a[0] - strictness) ? b : a))[0];
